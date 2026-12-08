/* SPDX-License-Identifier: GPL-2.0-only WITH Linux-syscall-note */
/*
 * /dev/wcn: raw access to the Marlin2 Wi-Fi/Bluetooth/FM chip on SDIO1
 * (ums9117-wcn.c, docs/connectivity.md). Root only; no policy in the
 * kernel, the protocol lives in user space (tools/wcnctl).
 *
 * read(2) returns one u32: the number of chip interrupt events (GPIO 18)
 * since the last read. Events only come while WCN_IOC_IRQ has set a mode
 * (nothing is requested at boot; the close of that file turns it off). It blocks until one arrives (O_NONBLOCK: -EAGAIN).
 * poll(2) reports POLLIN while an event is pending. The interrupt stays
 * masked after an event until WCN_IOC_IRQ_ARM: service the chip first
 * (the status register is function 0 0x1f0, acknowledge at 0x1d0).
 */
#ifndef UMS9117_WCN_UAPI_H
#define UMS9117_WCN_UAPI_H

#include <linux/ioctl.h>
#include <linux/types.h>

#define WCN_IO_MAX	8192	/* bytes per transfer, every ioctl below */

/*
 * wcn_info.version:
 * 1  function-1 transfers went through sdio_memcpy_toio/fromio: a length
 *    that is not a multiple of 512 sent its tail to address + blocks, and
 *    exactly 512 bytes went in byte mode. User space split and padded.
 * 2  as stock (docs/connectivity.md section 4): whole 512-byte blocks in block mode,
 *    then the rest in byte mode, all to the same SDIO address (CMD53 on
 *    function 1, WCN_IOC_DT, WCN_IOC_PT). The GPIO 18 interrupt is
 *    requested only by WCN_IOC_IRQ and given back by WCN_IRQ_OFF or the
 *    close of the file that set it; hits that are not GPIO 18 are parked.
 */
#define WCN_UAPI_VERSION	2

/* CMD52: one byte, function 0 or 1, 17-bit address */
struct wcn_cmd52 {
	__u32 addr;
	__u8 func;
	__u8 write;		/* 0 read, 1 write */
	__u8 val;		/* in for a write, out for a read */
	__u8 pad;
};

/*
 * CMD53, function 0 (byte mode, at most 512 bytes) or 1 (any length up to
 * WCN_IO_MAX). incr = 0 keeps the address fixed (packet mode, function 1
 * address 0x20); incr = 1 counts up inside each command. Function 1, version
 * 2: whole blocks then a byte-mode tail, every command to the same addr.
 */
struct wcn_cmd53 {
	__u64 buf;		/* user pointer */
	__u32 addr;
	__u32 len;
	__u8 func;
	__u8 write;
	__u8 incr;
	__u8 pad;
	__u32 pad2;
};

/*
 * Direct transfer: the chip's own address space (RAM, registers). The
 * driver sets the 32-bit address (function 0 0x15c) and moves the data
 * through function 1 address 0x0f. len is 1 up to WCN_IO_MAX.
 */
struct wcn_dt {
	__u64 buf;
	__u32 addr;
	__u32 len;
	__u32 write;
	__u32 pad;
};

/*
 * Packet mode: CMD53 on function 1 address 0x20, fixed address. A write
 * is padded with zeros up to a multiple of 512 bytes (len any size up to
 * WCN_IO_MAX) and goes in block mode (version 2; 512 bytes = one block). A
 * read takes exactly len bytes, a multiple of 512.
 */
struct wcn_pt {
	__u64 buf;
	__u32 len;
	__u32 write;
};

/* GPIO 18 and the driver's view of it */
struct wcn_pin {
	__u32 level;		/* pin level now (data register bit) */
	__u32 ris;		/* raw interrupt status bit */
	__u32 mis;		/* masked interrupt status bit */
	__u32 ie;		/* interrupt enable bit */
	__u32 others;		/* masked status of every OTHER gpio line (bank bits OR-ed) */
	__u32 events;		/* events counted since the interrupt was enabled */
	__u32 mode;		/* WCN_IRQ_* now */
	__u32 irq_ok;		/* request_irq done */
};

struct wcn_info {
	__u32 chip_id;		/* 0x23490001 for this phone */
	__u32 fw_size;		/* bytes written by the last download, 0 = none */
	__u32 cpu_running;	/* the driver released the chip CPU */
	__u32 version;		/* WCN_UAPI_VERSION of the running kernel */
	char state[64];		/* same text as the sysfs "state" file */
};

#define WCN_IRQ_OFF		0
#define WCN_IRQ_LEVEL_HIGH	1	/* the stock/Unisoc choice, default */
#define WCN_IRQ_LEVEL_LOW	2
#define WCN_IRQ_RISING		3
#define WCN_IRQ_FALLING		4

#define WCN_RELOAD_START	1	/* release the CPU after the download */

#define WCN_POWER_OFF		0	/* chip enable and reset low */
#define WCN_POWER_CYCLE		1	/* stock power-up pulses + SDIO re-init, function 1 enabled */

#define WCN_IOC_MAGIC	'W'
#define WCN_IOC_CMD52	_IOWR(WCN_IOC_MAGIC, 1, struct wcn_cmd52)
#define WCN_IOC_CMD53	_IOWR(WCN_IOC_MAGIC, 2, struct wcn_cmd53)
#define WCN_IOC_DT	_IOWR(WCN_IOC_MAGIC, 3, struct wcn_dt)
#define WCN_IOC_PT	_IOWR(WCN_IOC_MAGIC, 4, struct wcn_pt)
#define WCN_IOC_IRQ	_IOW(WCN_IOC_MAGIC, 5, __u32)	/* WCN_IRQ_* */
#define WCN_IOC_IRQ_ARM	_IO(WCN_IOC_MAGIC, 6)
#define WCN_IOC_PIN	_IOR(WCN_IOC_MAGIC, 7, struct wcn_pin)
#define WCN_IOC_CPU	_IOW(WCN_IOC_MAGIC, 8, __u32)	/* 0 hold in reset, 1 release */
#define WCN_IOC_RELOAD	_IOW(WCN_IOC_MAGIC, 9, __u32)	/* WCN_RELOAD_* */
#define WCN_IOC_POWER	_IOW(WCN_IOC_MAGIC, 10, __u32)	/* WCN_POWER_* */
#define WCN_IOC_INFO	_IOR(WCN_IOC_MAGIC, 11, struct wcn_info)

#endif
