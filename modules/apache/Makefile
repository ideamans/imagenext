# mod_imagenext.so for the Apache httpd of the system it is built on.
#
#   cargo build --release -p imagenext-ffi        # -> $(CARGO_TARGET_DIR)/release/libimagenext_ffi.a
#   make -C modules/apache FFI_LIB=<that .a> [CONVERTER=/usr/libexec/imagenext/imagenext-convert] [APXS=apxs]
#   make -C modules/apache install DESTDIR=<pkg root>    # apxs' LIBEXECDIR, no httpd.conf edit
#
#   make -C modules/apache test [FFI_LIB=<that .a>]      # no Apache needed: tests/test_{spawn,ffi}.c
#
# build.sh does both steps. The converter path is compiled in: Linux
# /usr/libexec/imagenext/imagenext-convert, FreeBSD /usr/local/libexec/imagenext/imagenext-convert.

APXS      ?= apxs
FFI_LIB   ?= ../../target/release/libimagenext_ffi.a
CONVERTER ?= /usr/libexec/imagenext/imagenext-convert
FFI_INC   ?= ../../crates/imagenext-ffi/include
LIBEXECDIR = $(shell $(APXS) -q LIBEXECDIR)
UNAME     := $(shell uname -s)

ifeq ($(UNAME),Linux)
  LDEXTRA = -Wl,--version-script=$(CURDIR)/exports.map -Wl,--gc-sections -lpthread -ldl -lm
else
  LDEXTRA = -Wl,--version-script=$(CURDIR)/exports.map -Wl,--gc-sections -lpthread -lm -lexecinfo
endif

all: mod_imagenext.so

inx_config.h: Makefile
	printf '#define INX_CONVERTER "%s"\n' '$(CONVERTER)' > $@

mod_imagenext.so: mod_imagenext.c inx_spawn.h inx_config.h $(FFI_LIB) exports.map $(FFI_INC)/imagenext.h
	$(APXS) -c -I$(FFI_INC) -I. -Wc,-Wall -Wc,-Wextra -Wc,-Wno-unused-parameter -Wc,-Wno-missing-field-initializers \
	  -o mod_imagenext.la mod_imagenext.c $(FFI_LIB) $(LDEXTRA)
	cp .libs/mod_imagenext.so $@
	strip --strip-unneeded $@ 2>/dev/null || strip -x $@

install: mod_imagenext.so
	install -d $(DESTDIR)$(LIBEXECDIR)
	install -m 0644 mod_imagenext.so $(DESTDIR)$(LIBEXECDIR)/mod_imagenext.so

# Unit tests without httpd: the detached start of the converter, and the C ABI against include/imagenext.h
# (the decisions themselves are tested in crates/imagenext-ffi).
CC        ?= cc
TESTFLAGS  = -Wall -Wextra -Werror -I. -I$(FFI_INC)

test: tests/test_spawn tests/test_ffi
	./tests/test_spawn
	./tests/test_ffi

tests/test_spawn: tests/test_spawn.c inx_spawn.h
	$(CC) $(TESTFLAGS) -o $@ tests/test_spawn.c

tests/test_ffi: tests/test_ffi.c $(FFI_INC)/imagenext.h $(FFI_LIB)
	$(CC) $(TESTFLAGS) -o $@ tests/test_ffi.c $(FFI_LIB) -lpthread -lm $(if $(filter Linux,$(UNAME)),-ldl,)

clean:
	rm -rf .libs *.la *.lo *.o *.slo mod_imagenext.so inx_config.h tests/test_spawn tests/test_ffi

.PHONY: all install clean test
