/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * ADI bus to the SC2720 PMIC on the itel IT9220 (Unisoc UMS9117), polled,
 * as fpdoom and ums9117-keypad.c do it. PMIC registers are addressed by
 * their physical alias: 0x40608000 + the offset Linux's sc27xx drivers use.
 *
 * Reads write the address to 0x28 and poll 0x2c until it holds data whose
 * bits 30:16 echo the address, so a read interleaved by another caller is
 * retried rather than taken for the wrong register. Kernel callers are kept
 * apart by disabling preemption around each transaction: the phone is
 * single-core, and with PREEMPT_RT (itel.config) a kernel thread can
 * otherwise be preempted between writing the address and reading the data,
 * or in the middle of a read-modify-write. Transactions take microseconds;
 * nothing here sleeps or runs in a hard interrupt. (mocord's own reads of
 * the same registers are not covered: the echo check retries those.)
 */
#ifndef UMS9117_ADI_H
#define UMS9117_ADI_H

#include <linux/errno.h>
#include <linux/io.h>
#include <linux/ktime.h>
#include <linux/preempt.h>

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
static inline int ums9117_adi_read_checked(struct ums9117_adi *adi, u32 addr, u32 *val)
{
	int tries;
	s32 a;

	for (tries = 0; tries < 5; tries++) {
		ktime_t end = ktime_add_us(ktime_get(), 5000);

		preempt_disable();
		writel_relaxed(addr, adi->base + 0x28);
		while ((a = readl_relaxed(adi->base + 0x2c)) < 0)
			if (ktime_after(ktime_get(), end))
				break;
		preempt_enable();
		if (a >= 0 && ((u32)a >> 16 & 0x7fff) == (addr >> 2 & 0x7fff)) {
			*val = (u16)a;
			return 0;
		}
	}
	adi->timeouts++;
	return -ETIMEDOUT;
}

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
static inline int ums9117_adi_write(struct ums9117_adi *adi, u32 addr, u32 val)
{
	ktime_t end = ktime_add_us(ktime_get(), 10000);

	preempt_disable();
	while (readl_relaxed(adi->base + 0x30) & 0x800)	/* write FIFO full */
		if (ktime_after(ktime_get(), end)) {
			preempt_enable();
			adi->timeouts++;
			return -ETIMEDOUT;
		}
	writel_relaxed(val, adi->base + (addr - UMS9117_ADI_PHYS));
	preempt_enable();
	return 0;
}

/* Read-modify-write; nothing is written when the read fails. */
static inline int ums9117_adi_update(struct ums9117_adi *adi, u32 addr,
				     u32 clear, u32 set)
{
	u32 v;
	int ret;

	preempt_disable();
	ret = ums9117_adi_read_checked(adi, addr, &v);
	if (!ret)
		ret = ums9117_adi_write(adi, addr, (v & ~clear) | set);
	preempt_enable();
	return ret;
}

#endif
