/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * ADI bus to the SC2720 PMIC on the itel IT9220 (Unisoc UMS9117), polled,
 * as fpdoom and ums9117-keypad.c do it. PMIC registers are addressed by
 * their physical alias: 0x40608000 + the offset Linux's sc27xx drivers use.
 *
 * Reads write the address to 0x28 and poll 0x2c until it holds data whose
 * bits 30:16 echo the address, so a read interleaved by another caller is
 * retried rather than taken for the wrong register. No lock: the kernel is
 * single-core without preemption (itel.config), and nothing here sleeps or
 * runs in an interrupt.
 */
#ifndef UMS9117_ADI_H
#define UMS9117_ADI_H

#include <linux/io.h>
#include <linux/ktime.h>

#define UMS9117_ADI_PHYS	0x40600000u
#define UMS9117_ADI_SIZE	0x10000u

struct ums9117_adi {
	void __iomem *base;		/* ioremap of UMS9117_ADI_PHYS */
	unsigned long timeouts;		/* reads or writes that gave up */
};

static inline u32 ums9117_adi_read(struct ums9117_adi *adi, u32 addr)
{
	int tries;
	s32 a = 0;

	for (tries = 0; tries < 5; tries++) {
		ktime_t end = ktime_add_us(ktime_get(), 5000);

		writel_relaxed(addr, adi->base + 0x28);
		while ((a = readl_relaxed(adi->base + 0x2c)) < 0)
			if (ktime_after(ktime_get(), end))
				break;
		if (a >= 0 && ((u32)a >> 16 & 0x7fff) == (addr >> 2 & 0x7fff))
			return (u16)a;
	}
	adi->timeouts++;
	return a < 0 ? 0xffff : (u16)a;
}

static inline void ums9117_adi_write(struct ums9117_adi *adi, u32 addr, u32 val)
{
	ktime_t end = ktime_add_us(ktime_get(), 10000);

	while (readl_relaxed(adi->base + 0x30) & 0x800)	/* write FIFO full */
		if (ktime_after(ktime_get(), end)) {
			adi->timeouts++;
			break;
		}
	writel_relaxed(val, adi->base + (addr - UMS9117_ADI_PHYS));
}

/*
 * Read-modify-write that never writes back a failed read: returns 0, or
 * -EIO (and writes nothing) when the read timed out.
 */
static inline int ums9117_adi_update(struct ums9117_adi *adi, u32 addr,
				     u32 clear, u32 set)
{
	unsigned long before = adi->timeouts;
	u32 v = ums9117_adi_read(adi, addr);

	if (adi->timeouts != before)
		return -EIO;
	ums9117_adi_write(adi, addr, (v & ~clear) | set);
	return 0;
}

#endif
