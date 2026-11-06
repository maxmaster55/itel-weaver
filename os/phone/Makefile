# WeaverOS RAM mode: glue.c + the Rust shell on fpdoom's UMS9117 layer.
#   ./build.sh   -> weaveros.bin (load at 0x80100000 with spd_dump)
FPDOOM ?= ../vendor/fpdoom
NAME = weaveros
TWO_STAGE = 0
T117 = 1
TOOLCHAIN ?= arm-none-eabi
RUSTLIB ?= target/armv7-linux-androideabi/release/libwos_phone.a

APP_SRCS = glue storage torch image tjpgd
SYS_SRCS += sdio
APP_SRCS += fatfs unicode
APP_CFLAGS += -I../vendor/fatfs -I../vendor/tjpgd
APP_OBJS1 = $(APP_SRCS:%=$(OBJDIR)/app/%.o)
APP_OBJS2 =
# The archive goes in through the link flags (OBJS feeds fpdoom's .d
# includes); --undefined pulls the shell's entry points out of it.
LD_EXTRA += $(foreach s,wos_init wos_key wos_frame wos_fps,-Wl,--undefined=$(s)) $(RUSTLIB)
APP_CFLAGS += -std=gnu99 -I$(SYSDIR)

include $(FPDOOM)/build_t117.make
