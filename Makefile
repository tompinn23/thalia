# Builds the probe NIF (c_src/) into $(MIX_APP_PATH)/priv/native, next to the FFmpeg libraries it
# links against (built by native/ffmpeg/build-ffmpeg.sh). Run by mix through elixir_make, which
# sets ERTS_INCLUDE_DIR and MIX_APP_PATH; on Windows it runs mingw32-make (see mix.exs).

ifeq ($(OS),Windows_NT)
  PLATFORM := windows-x86_64
  NIF_EXT := dll
  FFMPEG_LIB_GLOB := *.dll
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
    FFMPEG_LIB_GLOB := *.dylib
  else
    PLATFORM := linux-x86_64
    # Find libav*.so.<major> next to the NIF.
    LDFLAGS += -Wl,-rpath,'$$ORIGIN'
    FFMPEG_LIB_GLOB := *.so.*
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

FFMPEG_DIST := native/ffmpeg/build/dist/$(PLATFORM)
ifeq ($(wildcard $(FFMPEG_DIST)/include),)
  $(error FFmpeg for $(PLATFORM) not found in $(FFMPEG_DIST): run native/ffmpeg/build-in-docker.sh $(PLATFORM))
endif

PRIV := $(MIX_APP_PATH)/priv/native
NIF := $(PRIV)/thalia_probe.$(NIF_EXT)
FFMPEG_LIBS := $(notdir $(wildcard $(FFMPEG_DIST)/$(FFMPEG_LIB_GLOB)))

CFLAGS += -std=c11 -O2 -Wall -Werror -I"$(ERTS_INCLUDE_DIR)" -I$(FFMPEG_DIST)/include
LDLIBS := -L$(FFMPEG_DIST)/lib -lavformat -lavcodec -lavutil

all: $(NIF) $(addprefix $(PRIV)/,$(FFMPEG_LIBS))

$(NIF): c_src/thalia_probe.c | $(PRIV)
	$(CC) $(CFLAGS) -shared $(LDFLAGS) -o $@ $< $(LDLIBS)

$(PRIV)/%: $(FFMPEG_DIST)/% | $(PRIV)
	$(call COPY,$<,$@)

$(PRIV):
	$(call MKDIR,$@)

clean:
	$(call RM,$(NIF) $(addprefix $(PRIV)/,$(FFMPEG_LIBS)))

.PHONY: all clean
