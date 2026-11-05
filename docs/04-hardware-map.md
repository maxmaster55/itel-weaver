# Hardware map — Unisoc UMS9117 (itel IT9220)

All addresses were recovered from the stock firmware by reverse engineering
BOOT0, BOOT1, FDL1 and the stock kernel (`KERNEL_IMG`, 67,424 functions
analysed in IDA 9.5).  "confirmed" means a real code reference was found, not
a guess.

## CPU and memory

| Property | Value | Source |
|---|---|---|
| Core | ARM Cortex-A7 (ARMv7-A) | `KERNEL_IMG` |
| RAM base | `0x80000000` | BOOT0/BOOT1 code and data |
| Stack at kernel entry | `0x800A0000` | BOOT1 `MOV SP, R2` |
| Kernel load address | `0x80E65E00` | BOOT1 `sub_80001D7E` |
| Kernel entry | `0x80E66000` | BOOT1 `sub_80000070(0x80E66000)` |

## UART — confirmed

| Register | Offset | Meaning |
|---|---|---|
| DATA | `+0x00` | write a byte to transmit |
| STATUS | `+0x0C` | bit `0xFF00` = transmitter busy |

Base addresses (kernel `sub_200D0CC8` in `sio.c`):

| Port | Base | Notes |
|---|---|---|
| UART0 | `0x70000000` | used by BOOT1 via its HAL table |
| UART1 | `0x70100000` | **FDL1 console** — confirmed by `sub_8DE8` |
| UART2 | `0x70200000` | referenced by FDL1 |

Confirmed reference (FDL1 `sub_8DE8`):

```c
while (*s != 0) {
    while ((MEMORY[0x7010000C] & 0xFF00) != 0)
        ;
    MEMORY[0x70100000] = (u8)*s++;
}
```

Clock gate: `0x71300000` — UART0 enable bits `0x2000` / `0x4000`
(kernel `sub_2004D868`, `sub_2004DB18`).

## LCD controller (LCDC) — confirmed

| Register | Address |
|---|---|
| LCDC block base | `0x20800000` |
| (register) | `0x20800110`, `0x20800114`, `0x20800118`, `0x2080011C` |

Driver file: `lcdc_drv_ums9117.c` — the LCD controller is specific to this
chip, and the kernel has `lcd_if_spi.c`, so the **panel is driven over SPI**,
not RGB.  That is good news: SPI panels need far less setup than an RGB
framebuffer pipeline.

The kernel's LCDC layer has named concepts we can reuse:

- layers with a framebuffer (`layer_ptr->alpha_base_addr`, 4-byte aligned)
- an OSD1 layer
- capture / trim rectangles
- `LCDC_DrvSetEndian`, `LCDC_AppSetCSPin` (chip-select pin for SPI)
- `LCDC_IRQ_NUM` interrupt types

Panel resolution on this model: **240 × 320**.

Backlight: `lcd_backlight.c`, `LCMBackLight value is %d, ON/OFF`.

## Keypad — confirmed

Driver file: `kpd_phy.c`.  Key-to-GPIO mapping is **read from the strap
register `0x4025002C`**, not hardcoded:

```c
case 1u:
    return ((MEMORY[0x4025002C] & 0x70) >> 4) | (8 * (MEMORY[0x4025002C] & 7));
case 2u:
    v4 = (MEMORY[0x4025002C] & 0x7000) >> 12;
    v5 = (MEMORY[0x4025002C] & 0x700) >> 8;
    return v4 | (8 * v5);
```

So each key number maps to a (row, col) style GPIO pair encoded in the strap
bits.  `keypad.c` is the higher-level driver.  `GPIO_TOTAL_CNT` bounds the
GPIO index space.

This means the keypad matrix is described by the SoC's pin straps — we do not
need a board-specific key table, we read the same register the vendor driver
reads.

## ADI — the slow register bus

Used by all three bootloaders for pins, clocks and straps.

| Register | Address |
|---|---|
| ADI base | `0x40600000` |
| ADI address (target register) | `0x40600028` |
| ADI data / read result | `0x4060002C` |
| ADI status | `0x40600030` (bit `0x800` = busy) |

Protocol (BOOT0 `sub_800019C8`, FDL1 `sub_6F8E` / `sub_6FB4`):

```c
ADI_ADDR = target;
do {
    data = ADI_DATA;          // negative => error
} while (data < 0);           // with a timeout

while (ADI_STATUS & 0x800) ;  // wait for not busy
*addr = value;                // write
```

## Pin / strap / clock blocks

| Block | Address | Contents |
|---|---|---|
| Pin & strap | `0x40250000` | `+0x04` `+0x08` (strap mask), `+0x10`, `+0x18`, `+0x1C`, `+0x28`, `+0x2C` (strap values / keypad map) |
| Clock + pinmux | `0x402E0000` | enable bits (`0x100`, `0x1000`, `0x20000`, `0x100000`) |
| Pinmux | `0x402A0000` | `+0x18` UART/JTAG mode select, `+0x488`, `+0x48C`, `+0x49C..` |
| Other | `0x40230000`, `0x402B0000`, `0x402D0000`, `0x403F0000`, `0x40410000`, `0x40600000` | |

UART/JTAG mode is selected by `0x402A0018` bits `0x40000000` / `0x80000000` /
`0x20000000` (BOOT0 `sub_8000193E`), and the mode is *detected* by reading
`0x1034` (mask) and `0x1038` (values, 4 bytes) — a strapped value of `16`
means UART, `17` means JTAG.

## Other peripherals present in the stock kernel

| Subsystem | Driver file | Notes |
|---|---|---|
| GPIO | `gpio_ext_drv.c` | `GPIO_TOTAL_CNT`, interrupt de-bounce |
| Timers | `timer_phy.c`, `timer_hal.c` | |
| RTC | `rtc_phy.c` | 32 kHz counter present |
| I2C | `_I2C0SrcSet`, `_I2C0Enable`, `_I2C1*` | |
| SPI | `spi_hal.c`, `lcd_if_spi.c` | used for the LCD panel |
| PWM | `_Pwm0/1/2Enable` | backlight / audio |
| ADC | `ReadADC` | headset button detection via GPIO+ADC |
| NAND | `_NandcEnable`, `NANDCTL_SetParam` | |
| USB | `usbservice_main.c`, `usbservice_isr.c` | |
| Backlight | `lcd_backlight.c` | |
| Audio | `layer1_audio.c` | |
| GNSS | `gnssmodem.bin` / `gnssbdmodem.bin` | separate modem images |

## What is still unknown

- The exact LCD panel controller part number and its SPI init sequence — the
  vendor's `lcd_if_spi.c` has it, it just needs reading.
- The framebuffer address the stock OS allocates for the UI.
- The DDR size/geometry (BOOT0's `dmc_*` init parses it; the part is 64 MB
  physical but the usable region needs confirming).
- Keypad debounce and the exact GPIO numbers for this board variant.
- Which of UART0 / UART1 is wired to the phone's external debug connector.

## How to use this file

Everything above is what our own kernel needs to talk to the hardware.  The
working copy lives in `src/kernel/include/board.h`.
