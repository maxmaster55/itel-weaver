# Living Pixels RAM test - built on fpdoom's UMS9117 system layer.
#   nix develop ../..#kernel -c make        -> living.bin
FPDOOM ?= ../../tools/fpdoom
NAME = living
TWO_STAGE = 0
T117 = 1
TOOLCHAIN ?= arm-none-eabi




APP_SRCS = main
APP_OBJS1 = $(APP_SRCS:%=$(OBJDIR)/app/%.o)
APP_OBJS2 =
APP_CFLAGS += -std=c99 -I$(SYSDIR)

include $(FPDOOM)/build_t117.make
