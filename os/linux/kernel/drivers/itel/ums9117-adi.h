/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * ADI bus to the SC2720 PMIC on the itel IT9220 (Unisoc UMS9117), polled.
 * PMIC registers are addressed by their physical alias: 0x40608000 + the
 * offset Linux's sc27xx drivers use.
 *
 * Implemented in ums9117-adi.c with a cross-driver mutex and bounded
 * preempt-off windows so kernel drivers never race on +0x28/+0x2c and
 * ADI contention never stalls RT interrupt threads (mocirq FIFO 80).
 */
#ifndef UMS9117_ADI_H
#define UMS9117_ADI_H

#include <linux/types.h>

#define UMS9117_ADI_PHYS	0x40600000u
#define UMS9117_ADI_SIZE	0x10000u

struct ums9117_adi {
	void __iomem *base;		/* ioremap of UMS9117_ADI_PHYS */
	unsigned long timeouts;		/* reads or writes that gave up */
};

/*
 * Read @addr into *@val. Returns 0, or -ETIMEDOUT (and leaves *@val alone)
 * when no answer echoing @addr came: a failed read is never data.
 */
int ums9117_adi_read_checked(struct ums9117_adi *adi, u32 addr, u32 *val);

/* Unchecked read for callers that only log: 0xffff when it failed. */
static inline u32 ums9117_adi_read(struct ums9117_adi *adi, u32 addr)
{
	u32 v = 0xffff;

	ums9117_adi_read_checked(adi, addr, &v);
	return v;
}

/*
 * Write @val to @addr. Returns -ETIMEDOUT without writing when the write
 * FIFO stays full (a write into a full FIFO is lost).
 */
int ums9117_adi_write(struct ums9117_adi *adi, u32 addr, u32 val);

/* Read-modify-write; nothing is written when the read fails. */
int ums9117_adi_update(struct ums9117_adi *adi, u32 addr, u32 clear, u32 set);

#endif
