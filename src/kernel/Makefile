# itel IT9220 custom kernel
#
#   make            build kernel.elf / kernel.bin
#   make payload    wrap the flat binary in a DHTB container
#   make clean
#
# Toolchain: uses arm-none-eabi-gcc when it is available (nix develop .#kernel),
# otherwise falls back to clang + lld, which cross-compile to ARM out of the
# box.  Set TOOLCHAIN=gcc or TOOLCHAIN=clang to force one.

TARGET  := kernel
BUILD   := build
SRCS    := src/start.S src/main.c

# --- toolchain selection -------------------------------------------------
ifeq ($(TOOLCHAIN),)
  ifneq ($(shell command -v arm-none-eabi-gcc 2>/dev/null),)
    TOOLCHAIN := gcc
  else
    TOOLCHAIN := clang
  endif
endif

ifeq ($(TOOLCHAIN),gcc)
  CROSS   ?= arm-none-eabi-
  CC      := $(CROSS)gcc
  LD      := $(CROSS)ld
  OBJCOPY := $(CROSS)objcopy
  SIZE    := $(CROSS)size
  # ld is invoked directly here, so it takes plain ld flags.
  LDFLAGS := -T link.ld --build-id=none
else
  CLANG   ?= clang
  LLD     ?= ld.lld
  CC      := $(CLANG) --target=arm-none-eabi
  # -B tells clang where to find ld.lld when it is not on PATH.
  LD      := $(CLANG) --target=arm-none-eabi -fuse-ld=lld -B$(dir $(LLD))
  OBJCOPY := objcopy
  SIZE    := size
  # clang is the driver here, so it wants -Wl, style flags.
  LDFLAGS := -nostdlib -Wl,-T,link.ld -Wl,--build-id=none
endif

ifeq ($(TOOLCHAIN),gcc)
  # The cross objcopy understands ARM.
  BINCMD := $(OBJCOPY) -O binary
else
  # The host objcopy does not ("Unable to recognise the architecture"), so
  # use our own ELF reader instead.
  BINCMD := python3 ../../src/tools/elf_to_bin.py
endif

ARCHFLAGS := -march=armv7-a -mfloat-abi=soft -mtune=cortex-a7

# Console UART.  Kept here so start.S and board.h cannot disagree.
#   0x70000000 = UART0, 0x70100000 = UART1 (FDL1's console), 0x70200000 = UART2
CONSOLE_UART_BASE ?= 0x70100000

CFLAGS := $(ARCHFLAGS) -marm \
          -ffreestanding -fno-builtin -fno-stack-protector -fno-pic \
          -Wall -Wextra -Werror \
          -O2 -g \
          -DCONSOLE_UART_BASE=$(CONSOLE_UART_BASE) \
          -Iinclude



OBJS := $(patsubst src/%.c,$(BUILD)/%.o,$(filter %.c,$(SRCS))) \
        $(patsubst src/%.S,$(BUILD)/%.o,$(filter %.S,$(SRCS)))

.PHONY: all clean payload
all: $(BUILD)/$(TARGET).elf $(BUILD)/$(TARGET).bin

$(BUILD):
	mkdir -p $(BUILD)

$(BUILD)/%.o: src/%.c | $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/%.o: src/%.S | $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/$(TARGET).elf: $(OBJS) link.ld
	$(LD) $(LDFLAGS) -o $@ $(OBJS)
	@$(SIZE) $@ 2>/dev/null || true

# Flat binary: exactly the bytes that go at the DHTB payload offset (0x200).
$(BUILD)/$(TARGET).bin: $(BUILD)/$(TARGET).elf
	$(BINCMD) $< $@

# Wrap in the DHTB container BOOT1 expects.
payload: $(BUILD)/$(TARGET).payload.bin

$(BUILD)/$(TARGET).payload.bin: $(BUILD)/$(TARGET).bin
	python3 ../../src/tools/dhtb_pack.py $< -o $@

clean:
	rm -rf $(BUILD)
