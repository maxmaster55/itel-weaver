/* SPDX-License-Identifier: GPL-2.0-only WITH Linux-syscall-note */
/*
 * /dev/gsmdsp: the GSM DSP of the itel IT9220 (Unisoc UMS9117).
 * Shared by the driver (ums9117-gsmdsp.c) and user space; docs/gsm-dsp.md.
 */
#ifndef UMS9117_GSMDSP_H
#define UMS9117_GSMDSP_H

#include <linux/ioctl.h>
#include <linux/types.h>

/* The DSP's RAM as the stock kernel lays it out (docs/gsm-dsp.md). */
#define GSMDSP_RAM_BASE		0x80100000u	/* shared block A */
#define GSMDSP_RAM_SIZE		0x00320000u	/* up to the LTE DSP's RAM */
#define GSMDSP_IMAGE_OFFSET	0x00020000u	/* gsmdsp.bin goes here */
#define GSMDSP_IMAGE_MAX	0x00300000u
#define GSMDSP_ENTRY_OFFSET	0x00020080u	/* image offset 0x80 */
#define GSMDSP_BLOCK_B_OFFSET	0x002a8000u	/* shared block B */
#define GSMDSP_READY_OFFSET	0x000b8000u	/* ready word: AP writes 1, DSP 2 */

/* The dual-port area in the chip's internal RAM (FrameInst, RespQ). */
#define GSMDSP_DP_BASE		0x00010c00u
#define GSMDSP_DP_SIZE		0x00001000u
#define GSMDSP_FRAMEINST_SLOTS	26
#define GSMDSP_FRAMEINST_SIZE	36
#define GSMDSP_DP_FRAMEINST_OUT	0x3a8		/* u16, the DSP's read index */
#define GSMDSP_DP_FRAMEINST_IN	0x3aa		/* u16, the AP's write index */
#define GSMDSP_DP_RESPQ		0x770		/* 8 x 12 bytes */
#define GSMDSP_RESPQ_SLOTS	8
#define GSMDSP_DP_RESPQ_OUT	0x7d0		/* u16, the AP's read index */
#define GSMDSP_DP_RESPQ_IN	0x7d2		/* u16, the DSP's write index */

/* mmap offsets */
#define GSMDSP_MMAP_RAM		0x00000000u	/* GSMDSP_RAM_SIZE bytes */
#define GSMDSP_MMAP_DP		0x01000000u	/* the page(s) around the dual-port area */

/* One frame instruction, as the stock layer 1 writes it (36 bytes). */
struct gsmdsp_frameinst {
	__u16 w[GSMDSP_FRAMEINST_SIZE / 2];
};

struct gsmdsp_frames {
	__u32 count;				/* 1..GSMDSP_FRAMEINST_SLOTS - 2 */
	__u32 written;				/* out: instructions queued */
	struct gsmdsp_frameinst inst[GSMDSP_FRAMEINST_SLOTS];
};

struct gsmdsp_start {
	__u32 entry;		/* byte offset in the DSP RAM; 0 = GSMDSP_ENTRY_OFFSET */
	__u32 wait_ms;		/* wait this long for the ready word (0 = do not wait) */
	__u32 ready;		/* out: last value of the ready word */
	__u32 waited_ms;	/* out */
};

/* Queues only: call KICK afterward. A failed KICK does not undo this command. */
struct gsmdsp_command {
	__u32 number;
	__u16 param[4];
};

struct gsmdsp_status {
	__u32 running;		/* released from reset by this driver */
	__u32 image_bytes;	/* bytes of firmware written since the last stop */
	__u32 reset_reg;	/* AON_APB + 0x130 */
	__u32 boot_vector;	/* AON_APB + 0x250 */
	__u32 boot_enable;	/* AON_APB + 0x254 */
	__u32 pmu_power;	/* PMU + 0xc4 */
	__u32 pmu_sleep;	/* PMU + 0xd4 */
	__u32 ready;		/* ready word */
	__u32 mbox_from_dsp;	/* mailbox messages from core 2 */
	__u32 mbox_other;	/* mailbox messages from other cores (dropped) */
	__u32 mbox_sent;	/* interrupts sent to the DSP */
	__u32 mbox_busy;	/* sends refused: the DSP's inbox was full */
	__u32 resp_read;	/* responses taken from RespQ */
	__u32 resp_lost;	/* responses dropped: nobody read the device */
	__u32 frames_written;
	__u32 frames_refused;	/* FrameInst queue full */
};

/* What read() returns: one or more of these. */
#define GSMDSP_EV_RESP		1	/* a RespQ entry */
#define GSMDSP_EV_MBOX		2	/* a mailbox message with no RespQ entry */

struct gsmdsp_event {
	__u32 type;
	__u32 word0;		/* RESP: id in the low byte.  MBOX: message, low half */
	__u16 param[4];		/* RESP: the four parameters.  MBOX: message, high half */
	__u64 time_ns;		/* CLOCK_MONOTONIC at the interrupt */
};

#define GSMDSP_IOC_MAGIC	'G'
#define GSMDSP_IOC_STOP		_IO(GSMDSP_IOC_MAGIC, 1)	/* hold the DSP in reset */
#define GSMDSP_IOC_START	_IOWR(GSMDSP_IOC_MAGIC, 2, struct gsmdsp_start)
#define GSMDSP_IOC_KICK		_IO(GSMDSP_IOC_MAGIC, 3)	/* interrupt the DSP */
#define GSMDSP_IOC_STATUS	_IOR(GSMDSP_IOC_MAGIC, 4, struct gsmdsp_status)
#define GSMDSP_IOC_FRAMES	_IOWR(GSMDSP_IOC_MAGIC, 5, struct gsmdsp_frames)
#define GSMDSP_IOC_COMMAND _IOW(GSMDSP_IOC_MAGIC, 6, struct gsmdsp_command)

#endif
