// inx_webp.c - still-image and animated WebP encoding for imagenext-codec.
//
// The pixels arrive already decoded (by the memory-safe Rust decoders), so no
// untrusted bytes are parsed here. The encoder settings follow what `cwebp`
// and `gif2webp` use for their default command lines:
//
//   still : cwebp -q <q> [-lossless] -metadata icc [-mt]
//   anim  : gif2webp [-mt]            (lossless, kmin=9, kmax=17)
//
// Compared with modernimage-lite the only intended differences are:
//   - the input is RGB/RGBA pixels instead of a JPEG/PNG/GIF byte stream;
//   - XMP and EXIF are never written (only ICC is kept).

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "webp/decode.h"
#include "webp/demux.h"
#include "webp/encode.h"
#include "webp/mux.h"

static int inx_copy_out(const uint8_t* src, size_t size, uint8_t** out,
                        size_t* out_size, char* err, size_t err_size) {
  uint8_t* const buf = (uint8_t*)malloc(size > 0 ? size : 1);
  if (buf == NULL) {
    snprintf(err, err_size, "out of memory");
    return 0;
  }
  memcpy(buf, src, size);
  *out = buf;
  *out_size = size;
  return 1;
}

// Adds the ICCP chunk (and optionally the loop count) by re-muxing `image`.
// On success the assembled file replaces the content of `assembled`.
static int inx_remux(const WebPData* image, const uint8_t* icc,
                     size_t icc_size, int set_loop, int loop_count,
                     WebPData* assembled, char* err, size_t err_size) {
  WebPMux* mux = WebPMuxCreate(image, /*copy_data=*/1);
  int ok = 0;
  if (mux == NULL) {
    snprintf(err, err_size, "could not create WebP mux");
    return 0;
  }
  if (set_loop) {
    WebPMuxAnimParams params;
    if (WebPMuxGetAnimationParams(mux, &params) != WEBP_MUX_OK) {
      snprintf(err, err_size, "could not read animation parameters");
      goto End;
    }
    params.loop_count = loop_count;
    if (WebPMuxSetAnimationParams(mux, &params) != WEBP_MUX_OK) {
      snprintf(err, err_size, "could not set loop count");
      goto End;
    }
  }
  if (icc != NULL && icc_size > 0) {
    WebPData chunk;
    chunk.bytes = icc;
    chunk.size = icc_size;
    if (WebPMuxSetChunk(mux, "ICCP", &chunk, /*copy_data=*/1) != WEBP_MUX_OK) {
      snprintf(err, err_size, "could not set ICC chunk");
      goto End;
    }
  }
  if (WebPMuxAssemble(mux, assembled) != WEBP_MUX_OK) {
    snprintf(err, err_size, "could not assemble WebP");
    goto End;
  }
  ok = 1;
End:
  WebPMuxDelete(mux);
  return ok;
}

// ---------------------------------------------------------------------------
// Still image

int inx_webp_encode(const uint8_t* pixels, int width, int height, int stride,
                    int channels, int lossless, float quality,
                    int thread_level, const uint8_t* icc, size_t icc_size,
                    uint8_t** out, size_t* out_size, char* err,
                    size_t err_size) {
  WebPConfig config;
  WebPPicture picture;
  WebPMemoryWriter writer;
  int ok = 0;

  *out = NULL;
  *out_size = 0;
  err[0] = '\0';

  if (!WebPConfigInit(&config) || !WebPPictureInit(&picture)) {
    snprintf(err, err_size, "libwebp version mismatch");
    return 0;
  }
  WebPMemoryWriterInit(&writer);

  config.lossless = lossless ? 1 : 0;
  if (!lossless) config.quality = quality;
  config.thread_level = thread_level ? 1 : 0;
  if (!WebPValidateConfig(&config)) {
    snprintf(err, err_size, "invalid WebP configuration");
    goto End;
  }

  // Same as cwebp: lossless works on ARGB, lossy imports straight to YUV420.
  picture.use_argb = lossless ? 1 : 0;
  picture.width = width;
  picture.height = height;
  if (channels == 4) {
    ok = WebPPictureImportRGBA(&picture, pixels, stride);
  } else if (channels == 3) {
    ok = WebPPictureImportRGB(&picture, pixels, stride);
  } else {
    snprintf(err, err_size, "unsupported channel count %d", channels);
    goto End;
  }
  if (!ok) {
    snprintf(err, err_size, "could not import pixels (error %d)",
             picture.error_code);
    goto End;
  }
  ok = 0;

  picture.writer = WebPMemoryWrite;
  picture.custom_ptr = &writer;
  if (!WebPEncode(&config, &picture)) {
    snprintf(err, err_size, "WebP encode failed (error %d)",
             picture.error_code);
    goto End;
  }

  if (icc != NULL && icc_size > 0) {
    WebPData image;
    WebPData assembled;
    image.bytes = writer.mem;
    image.size = writer.size;
    WebPDataInit(&assembled);
    if (!inx_remux(&image, icc, icc_size, 0, 0, &assembled, err, err_size)) {
      goto End;
    }
    ok = inx_copy_out(assembled.bytes, assembled.size, out, out_size, err,
                      err_size);
    WebPDataClear(&assembled);
  } else {
    ok = inx_copy_out(writer.mem, writer.size, out, out_size, err, err_size);
  }

End:
  WebPMemoryWriterClear(&writer);
  WebPPictureFree(&picture);
  return ok;
}

// ---------------------------------------------------------------------------
// Animation (GIF -> WebP). Rust composes every frame onto the full canvas
// exactly like gif2webp does, then hands the canvas over frame by frame.

typedef struct {
  WebPAnimEncoder* enc;
  WebPConfig config;
  WebPPicture canvas;
  int frames;
} InxAnim;

void* inx_anim_new(int width, int height, uint32_t bgcolor, int thread_level,
                   char* err, size_t err_size) {
  WebPAnimEncoderOptions options;
  InxAnim* const anim = (InxAnim*)calloc(1, sizeof(*anim));
  err[0] = '\0';
  if (anim == NULL) {
    snprintf(err, err_size, "out of memory");
    return NULL;
  }
  if (!WebPConfigInit(&anim->config) ||
      !WebPAnimEncoderOptionsInit(&options) ||
      !WebPPictureInit(&anim->canvas)) {
    snprintf(err, err_size, "libwebp version mismatch");
    free(anim);
    return NULL;
  }
  anim->config.lossless = 1;  // gif2webp default
  anim->config.thread_level = thread_level ? 1 : 0;
  options.kmin = 9;  // gif2webp defaults for lossless
  options.kmax = 17;
  options.anim_params.bgcolor = bgcolor;
  if (!WebPValidateConfig(&anim->config)) {
    snprintf(err, err_size, "invalid WebP configuration");
    free(anim);
    return NULL;
  }
  anim->canvas.width = width;
  anim->canvas.height = height;
  anim->canvas.use_argb = 1;
  if (!WebPPictureAlloc(&anim->canvas)) {
    snprintf(err, err_size, "could not allocate canvas");
    free(anim);
    return NULL;
  }
  anim->enc = WebPAnimEncoderNew(width, height, &options);
  if (anim->enc == NULL) {
    snprintf(err, err_size, "could not create animation encoder");
    WebPPictureFree(&anim->canvas);
    free(anim);
    return NULL;
  }
  return anim;
}

// `argb` holds width*height pixels packed as 0xAARRGGBB.
int inx_anim_add(void* handle, const uint32_t* argb, int timestamp_ms,
                 char* err, size_t err_size) {
  InxAnim* const anim = (InxAnim*)handle;
  int y;
  err[0] = '\0';
  for (y = 0; y < anim->canvas.height; ++y) {
    memcpy(anim->canvas.argb + (size_t)y * anim->canvas.argb_stride,
           argb + (size_t)y * anim->canvas.width,
           (size_t)anim->canvas.width * sizeof(uint32_t));
  }
  if (!WebPAnimEncoderAdd(anim->enc, &anim->canvas, timestamp_ms,
                          &anim->config)) {
    snprintf(err, err_size, "could not add frame %d: %s", anim->frames,
             WebPAnimEncoderGetError(anim->enc));
    return 0;
  }
  ++anim->frames;
  return 1;
}

int inx_anim_finish(void* handle, int end_timestamp_ms, int set_loop,
                    int loop_count, const uint8_t* icc, size_t icc_size,
                    uint8_t** out, size_t* out_size, char* err,
                    size_t err_size) {
  InxAnim* const anim = (InxAnim*)handle;
  WebPData data;
  int ok = 0;
  *out = NULL;
  *out_size = 0;
  err[0] = '\0';
  WebPDataInit(&data);

  if (!WebPAnimEncoderAdd(anim->enc, NULL, end_timestamp_ms, NULL)) {
    snprintf(err, err_size, "could not flush animation: %s",
             WebPAnimEncoderGetError(anim->enc));
    goto End;
  }
  if (!WebPAnimEncoderAssemble(anim->enc, &data)) {
    snprintf(err, err_size, "could not assemble animation: %s",
             WebPAnimEncoderGetError(anim->enc));
    goto End;
  }
  if (set_loop || (icc != NULL && icc_size > 0)) {
    WebPData assembled;
    WebPDataInit(&assembled);
    if (!inx_remux(&data, icc, icc_size, set_loop, loop_count, &assembled, err,
                   err_size)) {
      goto End;
    }
    WebPDataClear(&data);
    data = assembled;
  }
  ok = inx_copy_out(data.bytes, data.size, out, out_size, err, err_size);
End:
  WebPDataClear(&data);
  return ok;
}

void inx_anim_free(void* handle) {
  InxAnim* const anim = (InxAnim*)handle;
  if (anim == NULL) return;
  WebPAnimEncoderDelete(anim->enc);
  WebPPictureFree(&anim->canvas);
  free(anim);
}

// ---------------------------------------------------------------------------
// Decoding (used by tests and by `imagenext verify` to measure quality).

int inx_webp_decode_rgba(const uint8_t* data, size_t size, int* width,
                         int* height, uint8_t** out) {
  *out = WebPDecodeRGBA(data, size, width, height);
  return *out != NULL;
}

void inx_webp_free_decoded(uint8_t* p) { WebPFree(p); }

// Decodes every frame of a (possibly animated) WebP to full-canvas RGBA.
// *out receives frame_count * width * height * 4 bytes (free with inx_free),
// *timestamps receives frame_count end timestamps in ms (free with inx_free).
int inx_webp_anim_decode(const uint8_t* data, size_t size, int* width,
                         int* height, int* frame_count, int* loop_count,
                         uint8_t** out, int** timestamps) {
  WebPAnimDecoderOptions options;
  WebPAnimDecoder* dec = NULL;
  WebPAnimInfo info;
  WebPData webp;
  size_t frame_bytes;
  int i = 0;
  *out = NULL;
  *timestamps = NULL;
  webp.bytes = data;
  webp.size = size;
  if (!WebPAnimDecoderOptionsInit(&options)) return 0;
  options.color_mode = MODE_RGBA;
  options.use_threads = 0;
  dec = WebPAnimDecoderNew(&webp, &options);
  if (dec == NULL) return 0;
  if (!WebPAnimDecoderGetInfo(dec, &info)) goto Error;
  frame_bytes = (size_t)info.canvas_width * info.canvas_height * 4;
  *out = (uint8_t*)malloc(frame_bytes * (info.frame_count > 0 ? info.frame_count : 1));
  *timestamps = (int*)malloc(sizeof(int) * (info.frame_count > 0 ? info.frame_count : 1));
  if (*out == NULL || *timestamps == NULL) goto Error;
  while (WebPAnimDecoderHasMoreFrames(dec) && i < (int)info.frame_count) {
    uint8_t* buf;
    int ts;
    if (!WebPAnimDecoderGetNext(dec, &buf, &ts)) goto Error;
    memcpy(*out + frame_bytes * i, buf, frame_bytes);
    (*timestamps)[i] = ts;
    ++i;
  }
  *width = (int)info.canvas_width;
  *height = (int)info.canvas_height;
  *frame_count = i;
  *loop_count = (int)info.loop_count;
  WebPAnimDecoderDelete(dec);
  return 1;
Error:
  free(*out);
  free(*timestamps);
  *out = NULL;
  *timestamps = NULL;
  WebPAnimDecoderDelete(dec);
  return 0;
}

void inx_free(uint8_t* p) { free(p); }
