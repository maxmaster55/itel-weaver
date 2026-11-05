# itel IT9220 custom kernel
#
#   make            build kernel.elf / kernel.bin
#   make payload    strip to a raw payload (what BOOT1 actually loads)
#   make package    wrap in a DHTB container
#   make flash-pac  rebuild the .pac with our kernel and write it out
#
# The toolchain lives in the nix dev shell:  nix develop .#kernel

CROSS   ?= arm-none-eabi-
CC      := $(CROSS)gcc
LD      := $(CROSS)ld
OBJCOPY := $(CROSS)objcopy
SIZE    := $(CROSS)size

BUILD   := build
TARGET  := kernel

CFLAGS := -march=armv7-a -mtune=cortex-a7 -marm \
          -ffreestanding -fno-builtin -fno-stack-protector \
          -Wall -Wextra -Werror \
          -O2 -g \
          -Iinclude

LDFLAGS := -nostdlib -nostartfiles -T link.ld

SRCS := src/start.S src/main.c
OBJS := $(patsubst src/%.c,$(BUILD)/%.o,$(filter %.c,$(SRCS))) \
        $(patsubst src/%.S,$(BUILD)/%.o,$(filter %.S,$(SRCS)))

.PHONY: all clean payload package payload-dhtb

all: $(BUILD)/$(TARGET).elf $(BUILD)/$(TARGET).bin

$(BUILD)/%.o: src/%.c | $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/%.o: src/%.S | $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD):
	mkdir -p $(BUILD)

$(BUILD)/$(TARGET).elf: $(OBJS) link.ld
	$(LD) $(LDFLAGS) -o $@ $(OBJS)
	$(SIZE) $@

# Flat binary: exactly the bytes that go at the DHTB payload offset.
$(BUILD)/$(TARGET).bin: $(BUILD)/$(TARGET).elf
	$(OBJCOPY) -O binary $< $@

# Wrap in the DHTB container BOOT1 expects.
payload: $(BUILD)/$(TARGET).payload.bin

$(BUILD)/$(TARGET).payload.bin: $(BUILD)/$(TARGET).bin
	python3 ../../src/tools/dhtb_pack.py $< -o $@

clean:
	rm -rf $(BUILD)
