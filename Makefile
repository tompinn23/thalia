# Builds the NIFs (c_src/) into $(MIX_APP_PATH)/priv/native, next to the libraries they link
# against: the probe NIF with FFmpeg's (the release native/ffmpeg/fetch-libs.sh downloads, which
# native/ffmpeg/build-ffmpeg.sh builds), the image NIF
# with libvips' (built by native/vips/build-vips.sh). The fingerprint NIF needs no libraries. Run by mix through elixir_make, which sets
# ERTS_INCLUDE_DIR and MIX_APP_PATH; on Windows it runs mingw32-make (see mix.exs).

ifeq ($(OS),Windows_NT)
  PLATFORM := windows-x86_64
  NIF_EXT := dll
  LIB_GLOB := *.dll
  # Same recipes whether make is started from cmd, PowerShell or Git Bash.
  SHELL := cmd.exe
  win = $(subst /,\,$(1))
  MKDIR = if not exist "$(call win,$(1))" mkdir "$(call win,$(1))"
  COPY = copy /Y "$(call win,$(1))" "$(call win,$(2))" >NUL
  RM = del /Q $(foreach f,$(1),"$(call win,$(f))") 2>NUL || exit 0
else
  UNAME := $(shell uname -s)
  ifeq ($(UNAME),Darwin)
    PLATFORM := macos-aarch64
    # The VM provides the enif_* symbols at load time.
    LDFLAGS += -undefined dynamic_lookup
    LIB_GLOB := *.dylib
  else
    PLATFORM := linux-x86_64
    # Find the libraries' lib*.so.<major> next to the NIF.
    LDFLAGS += -Wl,-rpath,'$$ORIGIN'
    LIB_GLOB := *.so.*
  endif
  NIF_EXT := so
  CFLAGS += -fPIC
  MKDIR = mkdir -p "$(1)"
  COPY = cp "$(1)" "$(2)"
  RM = rm -f $(1)
endif

ifeq ($(origin CC),default)
  CC := gcc
endif

FFMPEG_DIST := native/ffmpeg/build/libs/$(PLATFORM)
ifeq ($(wildcard $(FFMPEG_DIST)/include),)
  $(error FFmpeg for $(PLATFORM) not found in $(FFMPEG_DIST): run native/ffmpeg/fetch-libs.sh $(PLATFORM))
endif
VIPS_DIST := native/vips/build/dist/$(PLATFORM)
ifeq ($(wildcard $(VIPS_DIST)/include),)
  $(error libvips for $(PLATFORM) not found in $(VIPS_DIST): run native/vips/build-vips.sh $(PLATFORM))
endif

PRIV := $(MIX_APP_PATH)/priv/native
PROBE_NIF := $(PRIV)/thalia_probe.$(NIF_EXT)
IMAGE_NIF := $(PRIV)/thalia_image.$(NIF_EXT)
FINGERPRINT_NIF := $(PRIV)/thalia_fingerprint.$(NIF_EXT)
FFMPEG_LIBS := $(notdir $(wildcard $(FFMPEG_DIST)/$(LIB_GLOB)))
VIPS_LIBS := $(notdir $(wildcard $(VIPS_DIST)/$(LIB_GLOB)))

CFLAGS += -std=c11 -O2 -Wall -Werror -I"$(ERTS_INCLUDE_DIR)"

all: $(PROBE_NIF) $(IMAGE_NIF) $(FINGERPRINT_NIF) $(addprefix $(PRIV)/,$(FFMPEG_LIBS) $(VIPS_LIBS))

# Linked against the shared libraries themselves (the release has no import libraries or
# unversioned links): MinGW's ld links DLLs directly, and elsewhere the versioned name is
# what the NIF then asks for.
$(PROBE_NIF): c_src/thalia_probe.c | $(PRIV)
	$(CC) $(CFLAGS) -I$(FFMPEG_DIST)/include -shared $(LDFLAGS) -o $@ $< \
		$(addprefix $(FFMPEG_DIST)/,$(FFMPEG_LIBS))

$(IMAGE_NIF): c_src/thalia_image.c | $(PRIV)
	$(CC) $(CFLAGS) -I$(VIPS_DIST)/include -I$(VIPS_DIST)/include/glib-2.0 -shared $(LDFLAGS) \
		-o $@ $< -L$(VIPS_DIST)/lib -lvips -lgobject-2.0 -lglib-2.0

$(FINGERPRINT_NIF): c_src/thalia_fingerprint.c | $(PRIV)
	$(CC) $(CFLAGS) -shared $(LDFLAGS) -o $@ $<

$(PRIV)/%: $(FFMPEG_DIST)/% | $(PRIV)
	$(call COPY,$<,$@)

$(PRIV)/%: $(VIPS_DIST)/% | $(PRIV)
	$(call COPY,$<,$@)

$(PRIV):
	$(call MKDIR,$@)

clean:
	$(call RM,$(PROBE_NIF) $(IMAGE_NIF) $(FINGERPRINT_NIF) $(addprefix $(PRIV)/,$(FFMPEG_LIBS) $(VIPS_LIBS)))

.PHONY: all clean
