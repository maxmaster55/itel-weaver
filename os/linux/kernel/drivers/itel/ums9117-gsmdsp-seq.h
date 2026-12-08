/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * The hardware sequences of the IT9220 GSM DSP driver, kept apart from the
 * Linux glue so that the same source runs on the PC:
 * src/re/gsmdsp_driver_check.c compiles this file against a recording I/O
 * layer and src/re/gsmdsp_driver_check.py compares what it does with the
 * stock kernel's own code run in Unicorn (src/re/gsmdsp_boot_emu.py).
 *
 * The includer provides
 *   u32  gd_r32(struct gd_hw *hw, int region, u32 offset);
 *   void gd_w32(struct gd_hw *hw, int region, u32 offset, u32 value);
 *   u16  gd_r16(...);  void gd_w16(...);
 *   void gd_copy_in(hw, region, offset, const void *src, n);
 *   void gd_copy_out(hw, region, offset, void *dst, n);
 *   void gd_delay_us(unsigned int us);
 * and the kernel's (or its own) u16/u32/bool types.
 *
 * Stock addresses in the comments are in the phone's KernelImg
 * (dump/hello-20261106-092734/kernel.bin); docs/gsm-dsp.md.
 */
#ifndef UMS9117_GSMDSP_SEQ_H
#define UMS9117_GSMDSP_SEQ_H

enum gd_region {
	GD_APB,		/* AON APB 0x402e0000 (+0x1000 set, +0x2000 clear) */
	GD_PMU,		/* PMU APB 0x402b0000 */
	GD_MBI,		/* mailbox inbox  0x400a0000: AP -> other cores */
	GD_MBO,		/* mailbox outbox 0x400a8000: other cores -> AP */
	GD_RAM,		/* DSP RAM 0x80100000 */
	GD_DP,		/* dual-port area, internal RAM 0x10c00 */
	GD_REGIONS
};

/* AON APB */
#define GD_APB_EB0_SET		0x1004
#define  GD_EB0_MBOX		0x00200000	/* 0x815252c2 */
#define GD_APB_6C		0x006c
#define  GD_6C_DSP_BITS		0x9620		/* 0x815b90d8; meaning not known */
#define GD_APB_RST		0x0130
#define  GD_RST_GSM_DSP		0x00020000	/* 0x815b9004 */
#define  GD_RST_LTE_DSP		0x00010000	/* 0x815b901e */
#define GD_APB_GDSP_VECTOR	0x0250		/* 0x815b9062 */
#define GD_APB_GDSP_BOOT_EN	0x0254		/* 0x815b9072 */

/* PMU APB (read only here; 0x8106408c) */
#define GD_PMU_POWER_STATE	0x00c4		/* bits 4:0: 0 = on, 7 = off */
#define GD_PMU_SLEEP_STATE	0x00d4		/* bits 7:4: 6 = awake */

/* Mailbox (mbox_phy.c; the same block as Linux's sprd-mailbox.c) */
#define GD_MB_ID		0x00
#define GD_MB_MSG_LO		0x04
#define GD_MB_MSG_HI		0x08
#define GD_MB_TRIGGER		0x0c
#define GD_MB_FIFO_RST		0x10
#define GD_MB_FIFO_STS		0x14
#define GD_MB_IRQ_STS		0x18
#define GD_MB_IRQ_MSK		0x1c
#define GD_MB_FIFO_DEPTH	0x24
#define GD_MB_CORE_GSM_DSP	2		/* 0x811ecf64, 0x811ecf80 */

#define GD_RAM_BASE		0x80100000u
#define GD_ENTRY		0x00020080u
#define GD_READY		0x000b8000u	/* 0x80f3f8e8 / 0x80f3f88e */
#define GD_IMAGE_44		0x00020044u	/* 0x80f3f6ca: := 0 */
#define GD_IMAGE_48		0x00020048u	/* 0x80f3f6e8: := 0xbb */
#define GD_BLOCK_B		0x002a8000u	/* shared block B, 0x803a8000 */
#define GD_BLOCK_B_CLEAR	0x0000b0acu	/* l1c_clear_td2 */

#define GD_FI_SLOTS		26
#define GD_FI_SIZE		36
#define GD_FI_OUT		0x3a8
#define GD_FI_IN		0x3aa
#define GD_CQ			0x70c
#define GD_CQ_SLOTS		8
#define GD_CQ_OUT		0x76c
#define GD_CQ_IN		0x76e
#define GD_RQ			0x770
#define GD_RQ_SLOTS		8
#define GD_RQ_OUT		0x7d0
#define GD_RQ_IN		0x7d2
#define GD_DP_USED		0xe00		/* 0x81476420 zeroes this much */

struct gd_hw;

/* 0x8147631e: the DSP writes these words too; read until two reads agree */
static inline u16 gd_dp_read(struct gd_hw *hw, u32 off)
{
	unsigned int tries = 0;
	u16 a, b;

	do {
		a = gd_r16(hw, GD_DP, off);
		b = gd_r16(hw, GD_DP, off);
	} while (a != b && ++tries <= 6);
	return b;
}

/* 0x81483830: write and read back until it sticks */
static inline void gd_dp_write(struct gd_hw *hw, u32 off, u16 val)
{
	unsigned int tries = 0;

	do {
		gd_w16(hw, GD_DP, off, val);
	} while (gd_r16(hw, GD_DP, off) != val && ++tries <= 6);
}

/* Hold the DSP in reset: the first two steps of 0x8119941e. */
static inline void gd_hw_stop(struct gd_hw *hw)
{
	gd_w32(hw, GD_APB, GD_APB_RST, gd_r32(hw, GD_APB, GD_APB_RST) | GD_RST_GSM_DSP);
	gd_w32(hw, GD_APB, GD_APB_GDSP_BOOT_EN,
	       gd_r32(hw, GD_APB, GD_APB_GDSP_BOOT_EN) & ~1u);
}

/*
 * What stock zeroes before the first start: the handshake words
 * (0x80f3f6b8) and the queues in the dual-port area (0x81476420).
 */
static inline void gd_hw_clear_shared(struct gd_hw *hw)
{
	u32 off;

	gd_w32(hw, GD_RAM, GD_IMAGE_44, 0);
	gd_w32(hw, GD_RAM, GD_READY, 0);
	gd_w32(hw, GD_RAM, GD_IMAGE_48, 0xbb);
	/*
	 * l1c_clear_td2, called from 0x80f3f6b8: zero 0xb0ac bytes of shared
	 * block B (second response queue at +0x1c9c, indices +0x1d14/+0x1d18).
	 * Our 3 MB image load leaves the file's 0xff padding there (docs/gsm-dsp.md).
	 */
	for (off = 0; off < GD_BLOCK_B_CLEAR; off += 2)
		gd_w16(hw, GD_RAM, GD_BLOCK_B + off, 0);
	for (off = 0; off < GD_DP_USED; off += 2)
		gd_w16(hw, GD_DP, off, 0);
}

/*
 * Start the DSP at byte offset @entry of its RAM.
 * @cold: the first start, 0x8119941e; otherwise the restart 0x80f3f8a8.
 * Both stock functions make these writes in this order; the ready word is
 * written by the restart only, and stock's wait (0x80f3f828) expects it.
 */
static inline void gd_hw_start(struct gd_hw *hw, u32 entry, bool cold)
{
	/*
	 * Only the restart sets the ready word. On the phone (docs/modem.md section
	 * 7.2) the DSP passes its boot stall when stock's cold start 0x8119941e
	 * runs, and stalls when this word was set to 1 first.
	 */
	if (!cold)
		gd_w32(hw, GD_RAM, GD_READY, 1);
	gd_hw_stop(hw);
	if (cold) {
		gd_w32(hw, GD_APB, GD_APB_RST,
		       gd_r32(hw, GD_APB, GD_APB_RST) | GD_RST_GSM_DSP);
		gd_w32(hw, GD_APB, GD_APB_6C,
		       gd_r32(hw, GD_APB, GD_APB_6C) | GD_6C_DSP_BITS);
	}
	/* the DSP counts 16-bit words */
	gd_w32(hw, GD_APB, GD_APB_GDSP_VECTOR, (GD_RAM_BASE + entry) >> 1);
	gd_delay_us(10);
	gd_w32(hw, GD_APB, GD_APB_GDSP_BOOT_EN,
	       gd_r32(hw, GD_APB, GD_APB_GDSP_BOOT_EN) | 1);
	gd_w32(hw, GD_APB, GD_APB_RST, gd_r32(hw, GD_APB, GD_APB_RST) & ~GD_RST_GSM_DSP);
}

static inline u32 gd_hw_ready(struct gd_hw *hw)
{
	return gd_r32(hw, GD_RAM, GD_READY);
}

/* 0x815252c2 */
static inline void gd_mbox_init(struct gd_hw *hw)
{
	gd_w32(hw, GD_APB, GD_APB_EB0_SET, GD_EB0_MBOX);
	gd_w32(hw, GD_MBO, GD_MB_FIFO_RST, 0);
	gd_w32(hw, GD_MBI, GD_MB_IRQ_MSK, 0xfffffffc);
	gd_w32(hw, GD_MBO, GD_MB_IRQ_MSK, 0xfffffffe);
}

static inline void gd_mbox_quiet(struct gd_hw *hw)
{
	gd_w32(hw, GD_MBI, GD_MB_IRQ_MSK, 0xffffffff);
	gd_w32(hw, GD_MBO, GD_MB_IRQ_MSK, 0xffffffff);
}

/*
 * 0x81525342: one message to @core. Returns false when that core's inbox
 * is full or blocked (stock then queues the message in software).
 */
static inline bool gd_mbox_send(struct gd_hw *hw, unsigned int core, u32 lo, u32 hi)
{
	u32 sts = gd_r32(hw, GD_MBI, GD_MB_FIFO_STS);

	if (sts & ((1u << core) | (1u << (core + 24))))
		return false;
	gd_w32(hw, GD_MBI, GD_MB_MSG_LO, lo);
	gd_w32(hw, GD_MBI, GD_MB_MSG_HI, hi);
	gd_w32(hw, GD_MBI, GD_MB_ID, core);
	gd_w32(hw, GD_MBI, GD_MB_TRIGGER, 1);
	return true;
}

/* 0x81525024: inbox interrupt (a delivery finished or was refused) */
static inline u32 gd_mbox_tx_irq(struct gd_hw *hw)
{
	u32 sts = gd_r32(hw, GD_MBI, GD_MB_FIFO_STS);

	gd_w32(hw, GD_MBI, GD_MB_FIFO_RST, sts & 0x00ffff00);
	gd_w32(hw, GD_MBI, GD_MB_IRQ_MSK, (sts & 0xff) ? 0xfffffffb : 0xfffffffc);
	gd_w32(hw, GD_MBI, GD_MB_IRQ_STS, 1);
	return sts;
}

/* 0x81525088: messages waiting in the outbox */
static inline unsigned int gd_mbox_rx_count(u32 sts, u32 depth)
{
	u32 wr = (sts >> 16) & 0xff, rd = (sts >> 24) & 0xff;

	if (wr == rd)
		return (sts & 4) ? depth : 0;
	return wr > rd ? wr - rd : depth - rd + wr;
}

/* 0x815250f2: take one message; returns the sending core */
static inline unsigned int gd_mbox_rx_pop(struct gd_hw *hw, u32 *lo, u32 *hi)
{
	unsigned int core;

	*lo = gd_r32(hw, GD_MBO, GD_MB_MSG_LO);
	*hi = gd_r32(hw, GD_MBO, GD_MB_MSG_HI);
	core = gd_r32(hw, GD_MBO, GD_MB_ID) & 7;
	gd_w32(hw, GD_MBO, GD_MB_TRIGGER, 1);
	return core;
}

/* 0x815251cc */
static inline void gd_mbox_rx_ack(struct gd_hw *hw, u32 sts)
{
	gd_w32(hw, GD_MBO, GD_MB_IRQ_STS, (sts & 0xff00) | 1);
}

/*
 * 0x81476854: queue one frame instruction. The slot after the write index
 * is filled, then the index moves; one slot always stays free.
 */
static inline bool gd_frame_put(struct gd_hw *hw, const u16 *inst)
{
	u16 in = gd_dp_read(hw, GD_FI_IN);
	u16 out = gd_dp_read(hw, GD_FI_OUT);

	if (in >= GD_FI_SLOTS || out >= GD_FI_SLOTS)
		return false;
	in++;

	if (in >= GD_FI_SLOTS)
		in -= GD_FI_SLOTS;
	if (in == out)
		return false;			/* stock asserts "FrameInst full!" */
	gd_copy_in(hw, GD_DP, in * GD_FI_SIZE, inst, GD_FI_SIZE);
	gd_dp_write(hw, GD_FI_IN, in);
	return true;
}

/* 0x81478ea8: publish a 12-byte command. Caller kicks separately. */
static inline bool gd_command_put(struct gd_hw *hw, const void *command)
{
	u16 in = gd_dp_read(hw, GD_CQ_IN);
	u16 out = gd_dp_read(hw, GD_CQ_OUT);

	if (in >= GD_CQ_SLOTS || out >= GD_CQ_SLOTS)
		return false;
	in = (in + 1) & (GD_CQ_SLOTS - 1);
	if (in == out)
		return false;
	gd_copy_in(hw, GD_DP, GD_CQ + in * 12, command, 12);
	gd_dp_write(hw, GD_CQ_IN, in);
	return true;
}

/* 0x814792e2: take one response; @resp gets 12 bytes */
static inline bool gd_resp_get(struct gd_hw *hw, void *resp)
{
	u16 in = gd_dp_read(hw, GD_RQ_IN);
	u16 out = gd_dp_read(hw, GD_RQ_OUT);

	if (in >= GD_RQ_SLOTS || out >= GD_RQ_SLOTS || in == out)
		return false;
	out = (out + 1) & (GD_RQ_SLOTS - 1);
	gd_copy_out(hw, GD_DP, GD_RQ + out * 12, resp, 12);
	gd_dp_write(hw, GD_RQ_OUT, out);
	return true;
}

#endif
