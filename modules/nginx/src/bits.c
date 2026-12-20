/*
 * Bit fields of ngx_http_request_t, read and written by the compiler that builds nginx.
 *
 * bindgen's accessors for these bit fields are wrong from nginx 1.29 on: a `port` (in_port_t) added before them makes
 * the bit field unit start at an offset that is not 4-aligned, and bindgen numbers the bits from another origin. On
 * nginx 1.30.8 (Amazon Linux 2023) `set_allow_ranges` set filter_need_temporary instead (the variant was read into
 * memory and sent without ranges), and `header_only` / `error_page` read other flags. C has the layout nginx has.
 */
#include <ngx_config.h>
#include <ngx_core.h>
#include <ngx_http.h>

void inx_ngx_set_allow_ranges(ngx_http_request_t *r) { r->allow_ranges = 1; }

void inx_ngx_set_root_tested(ngx_http_request_t *r, ngx_uint_t on) { r->root_tested = on ? 1 : 0; }

ngx_uint_t inx_ngx_header_only(ngx_http_request_t *r) { return r->header_only; }

ngx_uint_t inx_ngx_error_page(ngx_http_request_t *r) { return r->error_page; }
