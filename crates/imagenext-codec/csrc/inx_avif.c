// inx_avif.c - AVIF encoding for imagenext-codec.
//
// The pixels arrive already decoded (by the memory-safe Rust decoders). The
// encoder fields are the values avifenc finalizes for the three presets that
// modernimage defined:
//
//   balanced: avifenc -q Q -s 6 --yuv 444 --cicp 1/1/1 --autotiling \
//                     -a tune=ssimulacra2 -j J
//   compact : avifenc -q Q -s 0 -d 10 --yuv 444 --cicp 1/1/1 --autotiling \
//                     -a tune=ssimulacra2 -j J
//   fast    : avifenc -q Q -s 9 --yuv 420 --cicp 1/13/6 --tilerowslog2 6 \
//                     --tilecolslog2 6 -a tune=ssimulacra2 -j J
//
// Compared with avifenc the intended differences are:
//   - (16-bit PNG input is passed as 16-bit RGB and encoded at 12 bits for
//     depth 0, as avifenc does.)
//   - RGB -> YUV always goes through avifImageRGBToYUV (avifenc can copy the
//     YUV planes of a 4:2:0 JPEG directly);
//   - EXIF orientation is applied to the pixels by the caller instead of being
//     stored as irot/imir, and EXIF/XMP are never written (only ICC is kept).

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "avif/avif.h"

int inx_avif_encode(const uint8_t* pixels, int width, int height, int stride,
                    int channels, int src_depth, int quality, int speed, int yuv420,
                    int depth, int cp, int tc, int mc, int auto_tiling,
                    int tile_rows_log2, int tile_cols_log2, int jobs,
                    const uint8_t* icc, size_t icc_size, uint8_t** out,
                    size_t* out_size, char* err, size_t err_size) {
  int ok = 0;
  avifResult res;
  avifImage* image = NULL;
  avifEncoder* encoder = NULL;
  avifRWData encoded = AVIF_DATA_EMPTY;
  avifRGBImage rgb;

  *out = NULL;
  *out_size = 0;
  err[0] = '\0';

  if (channels != 3 && channels != 4) {
    snprintf(err, err_size, "unsupported channel count %d", channels);
    return 0;
  }

  // depth 0 = follow the source like avifenc: 8-bit stays 8, 16-bit becomes 12.
  image = avifImageCreate((uint32_t)width, (uint32_t)height,
                          (uint32_t)(depth > 0 ? depth : (src_depth > 8 ? 12 : 8)),
                          yuv420 ? AVIF_PIXEL_FORMAT_YUV420
                                 : AVIF_PIXEL_FORMAT_YUV444);
  if (image == NULL) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  image->colorPrimaries = (avifColorPrimaries)cp;
  image->transferCharacteristics = (avifTransferCharacteristics)tc;
  image->matrixCoefficients = (avifMatrixCoefficients)mc;
  image->yuvRange = AVIF_RANGE_FULL;
  image->alphaPremultiplied = AVIF_FALSE;

  if (icc != NULL && icc_size > 0) {
    res = avifImageSetProfileICC(image, icc, icc_size);
    if (res != AVIF_RESULT_OK) {
      snprintf(err, err_size, "could not set ICC profile: %s",
               avifResultToString(res));
      goto End;
    }
  }

  avifRGBImageSetDefaults(&rgb, image);
  rgb.format = (channels == 4) ? AVIF_RGB_FORMAT_RGBA : AVIF_RGB_FORMAT_RGB;
  rgb.depth = (uint32_t)(src_depth > 8 ? 16 : 8);
  rgb.pixels = (uint8_t*)pixels;
  rgb.rowBytes = (uint32_t)stride;
  rgb.chromaDownsampling = AVIF_CHROMA_DOWNSAMPLING_AUTOMATIC;
  res = avifImageRGBToYUV(image, &rgb);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "RGB to YUV conversion failed: %s",
             avifResultToString(res));
    goto End;
  }

  encoder = avifEncoderCreate();
  if (encoder == NULL) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  encoder->maxThreads = (jobs > 0) ? jobs : 1;
  encoder->codecChoice = AVIF_CODEC_CHOICE_AUTO;
  encoder->speed = speed;
  encoder->quality = quality;
  encoder->qualityAlpha = quality;
  encoder->minQuantizer = AVIF_QUANTIZER_BEST_QUALITY;
  encoder->maxQuantizer = AVIF_QUANTIZER_WORST_QUALITY;
  encoder->minQuantizerAlpha = AVIF_QUANTIZER_BEST_QUALITY;
  encoder->maxQuantizerAlpha = AVIF_QUANTIZER_WORST_QUALITY;
  encoder->autoTiling = auto_tiling ? AVIF_TRUE : AVIF_FALSE;
  encoder->tileRowsLog2 = tile_rows_log2;
  encoder->tileColsLog2 = tile_cols_log2;

  res = avifEncoderSetCodecSpecificOption(encoder, "tune", "ssimulacra2");
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "could not set tune=ssimulacra2: %s",
             avifResultToString(res));
    goto End;
  }

  res = avifEncoderAddImage(encoder, image, 1, AVIF_ADD_IMAGE_FLAG_SINGLE);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "AVIF encode failed: %s", avifResultToString(res));
    goto End;
  }
  res = avifEncoderFinish(encoder, &encoded);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "AVIF finish failed: %s", avifResultToString(res));
    goto End;
  }

  *out = (uint8_t*)malloc(encoded.size > 0 ? encoded.size : 1);
  if (*out == NULL) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  memcpy(*out, encoded.data, encoded.size);
  *out_size = encoded.size;
  ok = 1;

End:
  avifRWDataFree(&encoded);
  if (encoder != NULL) avifEncoderDestroy(encoder);
  if (image != NULL) avifImageDestroy(image);
  if (!ok && err[0] == '\0') snprintf(err, err_size, "AVIF encode failed");
  return ok;
}

// Decodes an AVIF to 8-bit RGBA (used by tests and `imagenext verify`).
int inx_avif_decode_rgba(const uint8_t* data, size_t size, int* width,
                         int* height, uint8_t** out, char* err,
                         size_t err_size) {
  int ok = 0;
  avifResult res;
  avifRGBImage rgb;
  avifImage* image = avifImageCreateEmpty();
  avifDecoder* decoder = avifDecoderCreate();
  *out = NULL;
  err[0] = '\0';
  memset(&rgb, 0, sizeof(rgb));
  if (image == NULL || decoder == NULL) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  res = avifDecoderReadMemory(decoder, image, data, size);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "AVIF decode failed: %s", avifResultToString(res));
    goto End;
  }
  avifRGBImageSetDefaults(&rgb, image);
  rgb.format = AVIF_RGB_FORMAT_RGBA;
  rgb.depth = 8;
  res = avifRGBImageAllocatePixels(&rgb);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  res = avifImageYUVToRGB(image, &rgb);
  if (res != AVIF_RESULT_OK) {
    snprintf(err, err_size, "YUV to RGB failed: %s", avifResultToString(res));
    goto End;
  }
  *width = (int)rgb.width;
  *height = (int)rgb.height;
  *out = (uint8_t*)malloc((size_t)rgb.width * rgb.height * 4);
  if (*out == NULL) {
    snprintf(err, err_size, "out of memory");
    goto End;
  }
  for (uint32_t y = 0; y < rgb.height; ++y) {
    memcpy(*out + (size_t)y * rgb.width * 4, rgb.pixels + (size_t)y * rgb.rowBytes,
           (size_t)rgb.width * 4);
  }
  ok = 1;
End:
  avifRGBImageFreePixels(&rgb);
  if (decoder != NULL) avifDecoderDestroy(decoder);
  if (image != NULL) avifImageDestroy(image);
  return ok;
}
