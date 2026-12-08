// SPDX-License-Identifier: GPL-2.0-only
/*
 * Shared ADI bus accessors for the SC2720 PMIC on the itel IT9220
 * (Unisoc UMS9117).
 *
 * Every kernel driver that talks to the PMIC (keypad, pmic, audio, lcd,
 * mmc, musb) goes through these helpers so concurrent callers never race
 * on the shared read-command / read-data registers (+0x28 / +0x2c) or
 * interleave read-modify-writes.
 *
 * Locking and PREEMPT_RT latency:
 * - Normal callers hold a global mutex (RT-mutex with priority inheritance
 *   under PREEMPT_RT), so RT interrupt threads (mocirq at FIFO 80) are
 *   never blocked by ADI serialization.
 * - Around each hardware poll, preemption is disabled only for a short
 *   bounded window (UMS9117_ADI_ATOMIC_US = 200 us, well below the 4.6 ms
 *   GSM DSP deadline) so normal ~20 us reads finish undisturbed by userspace
 *   (mocord), while contended or stuck transactions fall back to preemptible
 *   polling.
 * - Panic / reboot / non-preemptible paths (upmic_restart during panic)
 *   bypass the sleeping mutex (safe on this UP SoC) and poll without
 *   sleeping.
 */
#include <linux/delay.h>
#include <linux/errno.h>
#include <linux/export.h>
#include <linux/io.h>
#include <linux/ktime.h>
#include <linux/mutex.h>
#include <linux/preempt.h>
#include <linux/printk.h>
#include <linux/processor.h>

#include "ums9117-adi.h"

#define UMS9117_ADI_ATOMIC_US	200
#define UMS9117_ADI_READ_US	5000
#define UMS9117_ADI_WRITE_US	10000

static DEFINE_MUTEX(ums9117_adi_lock);

static bool adi_lock(bool *sleepable)
{
	*sleepable = !oops_in_progress && preemptible();
	if (*sleepable) {
		mutex_lock(&ums9117_adi_lock);
		return true;
	}
	return false;
}

static void adi_unlock(bool locked)
{
	if (locked)
		mutex_unlock(&ums9117_adi_lock);
}

static int adi_read_locked(struct ums9117_adi *adi, u32 addr, u32 *val,
			   bool sleepable)
{
	int tries;
	s32 a;

	for (tries = 0; tries < 5; tries++) {
		ktime_t now = ktime_get();
		ktime_t atomic_end = ktime_add_us(now, UMS9117_ADI_ATOMIC_US);
		ktime_t end = ktime_add_us(now, UMS9117_ADI_READ_US);

		preempt_disable();
		writel_relaxed(addr, adi->base + 0x28);
		while ((a = readl_relaxed(adi->base + 0x2c)) < 0) {
			if (ktime_after(ktime_get(), atomic_end))
				break;
			cpu_relax();
		}
		preempt_enable();

		while (a < 0) {
			if (ktime_after(ktime_get(), end))
				break;
			if (sleepable)
				usleep_range(50, 100);
			else
				cpu_relax();
			a = readl_relaxed(adi->base + 0x2c);
		}

		if (a >= 0 && ((u32)a >> 16 & 0x7fff) == (addr >> 2 & 0x7fff)) {
			*val = (u16)a;
			return 0;
		}
	}
	adi->timeouts++;
	return -ETIMEDOUT;
}

static int adi_write_locked(struct ums9117_adi *adi, u32 addr, u32 val,
			    bool sleepable)
{
	ktime_t end = ktime_add_us(ktime_get(), UMS9117_ADI_WRITE_US);
	bool full;

	for (;;) {
		ktime_t atomic_end = ktime_add_us(ktime_get(), UMS9117_ADI_ATOMIC_US);

		preempt_disable();
		while ((full = !!(readl_relaxed(adi->base + 0x30) & 0x800))) {
			if (ktime_after(ktime_get(), atomic_end))
				break;
			cpu_relax();
		}
		if (!full) {
			writel_relaxed(val, adi->base + (addr - UMS9117_ADI_PHYS));
			preempt_enable();
			return 0;
		}
		preempt_enable();

		if (ktime_after(ktime_get(), end)) {
			adi->timeouts++;
			return -ETIMEDOUT;
		}
		if (sleepable)
			usleep_range(50, 100);
		else
			cpu_relax();
	}
}

int ums9117_adi_read_checked(struct ums9117_adi *adi, u32 addr, u32 *val)
{
	bool sleepable, locked;
	int ret;

	locked = adi_lock(&sleepable);
	ret = adi_read_locked(adi, addr, val, sleepable);
	adi_unlock(locked);
	return ret;
}
EXPORT_SYMBOL_GPL(ums9117_adi_read_checked);

int ums9117_adi_write(struct ums9117_adi *adi, u32 addr, u32 val)
{
	bool sleepable, locked;
	int ret;

	locked = adi_lock(&sleepable);
	ret = adi_write_locked(adi, addr, val, sleepable);
	adi_unlock(locked);
	return ret;
}
EXPORT_SYMBOL_GPL(ums9117_adi_write);

int ums9117_adi_update(struct ums9117_adi *adi, u32 addr, u32 clear, u32 set)
{
	bool sleepable, locked;
	u32 v;
	int ret;

	locked = adi_lock(&sleepable);
	ret = adi_read_locked(adi, addr, &v, sleepable);
	if (!ret)
		ret = adi_write_locked(adi, addr, (v & ~clear) | set, sleepable);
	adi_unlock(locked);
	return ret;
}
EXPORT_SYMBOL_GPL(ums9117_adi_update);
