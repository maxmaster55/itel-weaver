// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117): the GSM DSP, as /dev/gsmdsp.
 *
 * The GSM signal processing of this phone runs on a CEVA TeakLite-4 core
 * next to the AP. The stock kernel reads its firmware (the gsmdsp partition,
 * 3 MB) to 0x80120000, points the DSP's boot vector at image offset 0x80 and
 * releases its reset; after that the AP's layer 1 feeds it one "frame
 * instruction" per TDMA frame through a queue in the chip's internal RAM,
 * gets answers through a second queue, and the two sides wake each other
 * through the Unisoc mailbox. docs/gsm-dsp.md has the evidence.
 *
 * This driver gives user space exactly that and no policy:
 *
 *   ioctl STOP          hold the DSP in reset
 *   pwrite()            copy firmware into the image area (while stopped)
 *   ioctl START         boot vector, release from reset, wait for "ready"
 *   ioctl FRAMES        queue frame instructions (atomic, like stock)
 *   ioctl KICK          interrupt the DSP
 *   read()/poll()       the DSP's responses, time-stamped in the interrupt
 *   mmap()              the DSP's RAM (shared blocks) and the dual-port area
 *   ioctl STATUS        registers and counters
 *
 * The register sequences are in ums9117-gsmdsp-seq.h and are checked on the
 * PC against the stock code (src/re/gsmdsp_driver_check.py). Nothing here
 * has run on a phone. Until a program opens the device and asks, the driver
 * touches nothing: the DSP stays as the stock system left it.
 */
#include <linux/delay.h>
#include <linux/interrupt.h>
#include <linux/io.h>
#include <linux/kfifo.h>
#include <linux/ktime.h>
#include <linux/miscdevice.h>
#include <linux/mm.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/poll.h>
#include <linux/slab.h>
#include <linux/uaccess.h>
#include <linux/wait.h>

#include "ums9117-gsmdsp.h"

struct gd_hw {
	void __iomem *base[6];
};

#define gd_r32(hw, region, off)		readl_relaxed((hw)->base[region] + (off))
#define gd_w32(hw, region, off, val)	writel_relaxed(val, (hw)->base[region] + (off))
#define gd_r16(hw, region, off)		readw_relaxed((hw)->base[region] + (off))
#define gd_w16(hw, region, off, val)	writew_relaxed(val, (hw)->base[region] + (off))
#define gd_copy_in(hw, region, off, src, n) \
	memcpy_toio((hw)->base[region] + (off), src, n)
#define gd_copy_out(hw, region, off, dst, n) \
	memcpy_fromio(dst, (hw)->base[region] + (off), n)
#define gd_delay_us(us)			udelay(us)

#include "ums9117-gsmdsp-seq.h"

#define GD_EVENTS	256	/* about a second of responses at one per frame */

struct gdsp {
	struct device *dev;
	struct miscdevice misc;
	struct gd_hw hw;
	resource_size_t ram_phys, dp_phys;
	u32 mbox_depth;
	int irq_tx, irq_rx;

	struct mutex lock;		/* stop, start, firmware writes */
	spinlock_t qlock;		/* queues, mailbox, counters */
	unsigned long open;		/* bit 0: one user at a time */
	bool irqs_on;
	bool started_once;
	struct gsmdsp_status st;

	DECLARE_KFIFO(events, struct gsmdsp_event, GD_EVENTS);
	wait_queue_head_t wait;
};

static void gdsp_push(struct gdsp *g, const struct gsmdsp_event *ev)
{
	if (!kfifo_put(&g->events, *ev))
		g->st.resp_lost++;
}

/* Outbox interrupt: the DSP (or another core) has sent the AP something. */
static irqreturn_t gdsp_rx_irq(int irq, void *data)
{
	struct gdsp *g = data;
	struct gsmdsp_event ev = { .time_ns = ktime_get_ns() };
	unsigned int n, from_dsp = 0, got = 0;
	u32 sts, lo = 0, hi = 0;
	struct { __le32 word0; __le16 param[4]; } resp;

	spin_lock(&g->qlock);
	sts = gd_r32(&g->hw, GD_MBO, GD_MB_FIFO_STS);
	for (n = gd_mbox_rx_count(sts, g->mbox_depth); n; n--) {
		u32 l, h;

		if (gd_mbox_rx_pop(&g->hw, &l, &h) == GD_MB_CORE_GSM_DSP) {
			from_dsp++;
			lo = l;
			hi = h;
		} else {
			g->st.mbox_other++;
		}
	}
	gd_mbox_rx_ack(&g->hw, sts);
	g->st.mbox_from_dsp += from_dsp;

	if (from_dsp) {
		/* stock's handler (0x8117f9f6) empties RespQ on every interrupt */
		while (gd_resp_get(&g->hw, &resp)) {
			ev.type = GSMDSP_EV_RESP;
			ev.word0 = le32_to_cpu(resp.word0);
			ev.param[0] = le16_to_cpu(resp.param[0]);
			ev.param[1] = le16_to_cpu(resp.param[1]);
			ev.param[2] = le16_to_cpu(resp.param[2]);
			ev.param[3] = le16_to_cpu(resp.param[3]);
			gdsp_push(g, &ev);
			g->st.resp_read++;
			got++;
		}
		if (!got) {
			ev.type = GSMDSP_EV_MBOX;
			ev.word0 = lo;
			ev.param[0] = hi;
			ev.param[1] = hi >> 16;
			gdsp_push(g, &ev);
		}
	}
	spin_unlock(&g->qlock);
	if (from_dsp)
		wake_up_interruptible(&g->wait);
	return IRQ_HANDLED;
}

/* Inbox interrupt: delivery status of what the AP sent. */
static irqreturn_t gdsp_tx_irq(int irq, void *data)
{
	struct gdsp *g = data;

	spin_lock(&g->qlock);
	gd_mbox_tx_irq(&g->hw);
	spin_unlock(&g->qlock);
	return IRQ_HANDLED;
}

static void gdsp_irqs(struct gdsp *g, bool on)
{
	unsigned long flags;

	if (g->irqs_on == on)
		return;
	if (on) {
		spin_lock_irqsave(&g->qlock, flags);
		gd_mbox_init(&g->hw);
		spin_unlock_irqrestore(&g->qlock, flags);
		enable_irq(g->irq_tx);
		enable_irq(g->irq_rx);
	} else {
		disable_irq(g->irq_rx);
		disable_irq(g->irq_tx);
		gd_mbox_quiet(&g->hw);
	}
	g->irqs_on = on;
}

static void gdsp_stop(struct gdsp *g)
{
	gdsp_irqs(g, false);
	gd_hw_stop(&g->hw);
	g->st.running = 0;
	g->st.image_bytes = 0;
	kfifo_reset(&g->events);
}

static int gdsp_start(struct gdsp *g, struct gsmdsp_start *s)
{
	u32 entry = s->entry ? s->entry : GD_ENTRY;
	u32 ms = 0;

	if (g->st.running)
		return -EBUSY;
	if (entry >= GSMDSP_RAM_SIZE || (entry & 1) || s->wait_ms > 5000)
		return -EINVAL;
	gd_hw_stop(&g->hw);
	gd_hw_clear_shared(&g->hw);
	gdsp_irqs(g, true);
	gd_hw_start(&g->hw, entry, !g->started_once);
	g->started_once = true;
	g->st.running = 1;
	/* stock polls every millisecond, 200 times (0x80f3f828) */
	s->ready = gd_hw_ready(&g->hw);
	while (s->ready != 2 && ms < s->wait_ms) {
		usleep_range(1000, 1500);
		ms++;
		s->ready = gd_hw_ready(&g->hw);
	}
	s->waited_ms = ms;
	dev_info(g->dev, "DSP started at RAM offset %#x, ready word %u after %u ms\n",
		 entry, s->ready, ms);
	return 0;
}

static int gdsp_frames(struct gdsp *g, struct gsmdsp_frames *f)
{
	unsigned long flags;
	u16 inst[GD_FI_SIZE / 2];
	unsigned int i, w;

	if (!f->count || f->count > GD_FI_SLOTS - 2)
		return -EINVAL;
	if (!g->st.running)
		return -ENXIO;
	f->written = 0;
	/* one burst, as stock writes them with interrupts off (0x81477e78) */
	spin_lock_irqsave(&g->qlock, flags);
	for (i = 0; i < f->count; i++) {
		for (w = 0; w < ARRAY_SIZE(inst); w++)
			inst[w] = (__force u16)cpu_to_le16(f->inst[i].w[w]);
		if (!gd_frame_put(&g->hw, inst)) {
			g->st.frames_refused++;
			break;
		}
		g->st.frames_written++;
		f->written++;
	}
	spin_unlock_irqrestore(&g->qlock, flags);
	return 0;
}

static int gdsp_kick(struct gdsp *g)
{
	unsigned long flags;
	bool ok;

	if (!g->st.running)
		return -ENXIO;
	spin_lock_irqsave(&g->qlock, flags);
	ok = gd_mbox_send(&g->hw, GD_MB_CORE_GSM_DSP, 0, 0);
	if (ok)
		g->st.mbox_sent++;
	else
		g->st.mbox_busy++;
	spin_unlock_irqrestore(&g->qlock, flags);
	return ok ? 0 : -EAGAIN;
}

static void gdsp_status(struct gdsp *g, struct gsmdsp_status *st)
{
	unsigned long flags;

	spin_lock_irqsave(&g->qlock, flags);
	*st = g->st;
	spin_unlock_irqrestore(&g->qlock, flags);
	st->reset_reg = gd_r32(&g->hw, GD_APB, GD_APB_RST);
	st->boot_vector = gd_r32(&g->hw, GD_APB, GD_APB_GDSP_VECTOR);
	st->boot_enable = gd_r32(&g->hw, GD_APB, GD_APB_GDSP_BOOT_EN);
	st->pmu_power = gd_r32(&g->hw, GD_PMU, GD_PMU_POWER_STATE);
	st->pmu_sleep = gd_r32(&g->hw, GD_PMU, GD_PMU_SLEEP_STATE);
	st->ready = gd_hw_ready(&g->hw);
}

static struct gdsp *gdsp_of(struct file *file)
{
	return container_of(file->private_data, struct gdsp, misc);
}

static int gdsp_open(struct inode *inode, struct file *file)
{
	struct gdsp *g = gdsp_of(file);

	int ret;

	if (test_and_set_bit(0, &g->open))
		return -EBUSY;
	/* requested but off: nothing is touched until a program starts the DSP */
	ret = request_irq(g->irq_tx, gdsp_tx_irq, IRQF_NO_AUTOEN, "gsmdsp-mbox-tx", g);
	if (!ret) {
		ret = request_irq(g->irq_rx, gdsp_rx_irq, IRQF_NO_AUTOEN, "gsmdsp-mbox-rx", g);
		if (ret)
			free_irq(g->irq_tx, g);
	}
	if (ret)
		clear_bit(0, &g->open);		/* -EBUSY: /dev/mocirq has the mailbox */
	return ret;
}

static int gdsp_release(struct inode *inode, struct file *file)
{
	struct gdsp *g = gdsp_of(file);

	/* a DSP nobody feeds must not keep the radio: back into reset */
	mutex_lock(&g->lock);
	if (g->st.running)
		gdsp_stop(g);
	mutex_unlock(&g->lock);
	gdsp_irqs(g, false);
	free_irq(g->irq_rx, g);
	free_irq(g->irq_tx, g);
	clear_bit(0, &g->open);
	return 0;
}

/* Firmware: plain writes at the image offset, only while the DSP is stopped. */
static ssize_t gdsp_write(struct file *file, const char __user *buf, size_t len,
			  loff_t *pos)
{
	struct gdsp *g = gdsp_of(file);
	size_t chunk, done = 0;
	u8 *tmp;
	int ret = 0;

	if (*pos < 0 || *pos >= GSMDSP_IMAGE_MAX)
		return -EFBIG;
	len = min_t(size_t, len, GSMDSP_IMAGE_MAX - *pos);
	tmp = kmalloc(PAGE_SIZE, GFP_KERNEL);
	if (!tmp)
		return -ENOMEM;
	mutex_lock(&g->lock);
	if (g->st.running || !(gd_r32(&g->hw, GD_APB, GD_APB_RST) & GD_RST_GSM_DSP)) {
		ret = -EBUSY;		/* ioctl STOP first */
		goto out;
	}
	while (done < len) {
		chunk = min_t(size_t, len - done, PAGE_SIZE);
		if (copy_from_user(tmp, buf + done, chunk)) {
			ret = -EFAULT;
			break;
		}
		memcpy_toio(g->hw.base[GD_RAM] + GSMDSP_IMAGE_OFFSET + *pos + done, tmp, chunk);
		done += chunk;
	}
	*pos += done;
	g->st.image_bytes += done;
out:
	mutex_unlock(&g->lock);
	kfree(tmp);
	return done ? done : ret;
}

static ssize_t gdsp_read(struct file *file, char __user *buf, size_t len, loff_t *pos)
{
	struct gdsp *g = gdsp_of(file);
	struct gsmdsp_event ev;
	size_t done = 0;
	int ret;

	if (len < sizeof(ev))
		return -EINVAL;
	if (kfifo_is_empty(&g->events)) {
		if (file->f_flags & O_NONBLOCK)
			return -EAGAIN;
		ret = wait_event_interruptible(g->wait, !kfifo_is_empty(&g->events));
		if (ret)
			return ret;
	}
	while (len - done >= sizeof(ev)) {
		spin_lock_irq(&g->qlock);
		ret = kfifo_get(&g->events, &ev);
		spin_unlock_irq(&g->qlock);
		if (!ret)
			break;
		if (copy_to_user(buf + done, &ev, sizeof(ev)))
			return -EFAULT;
		done += sizeof(ev);
	}
	return done;
}

static __poll_t gdsp_poll(struct file *file, poll_table *wait)
{
	struct gdsp *g = gdsp_of(file);

	poll_wait(file, &g->wait, wait);
	return kfifo_is_empty(&g->events) ? 0 : EPOLLIN | EPOLLRDNORM;
}

static long gdsp_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct gdsp *g = gdsp_of(file);
	void __user *up = (void __user *)arg;
	long ret = 0;

	switch (cmd) {
	case GSMDSP_IOC_STOP:
		mutex_lock(&g->lock);
		gdsp_stop(g);
		mutex_unlock(&g->lock);
		return 0;
	case GSMDSP_IOC_START: {
		struct gsmdsp_start s;

		if (copy_from_user(&s, up, sizeof(s)))
			return -EFAULT;
		mutex_lock(&g->lock);
		ret = gdsp_start(g, &s);
		mutex_unlock(&g->lock);
		if (!ret && copy_to_user(up, &s, sizeof(s)))
			ret = -EFAULT;
		return ret;
	}
	case GSMDSP_IOC_KICK:
		mutex_lock(&g->lock);
		ret = gdsp_kick(g);
		mutex_unlock(&g->lock);
		return ret;
	case GSMDSP_IOC_COMMAND: {
		struct gsmdsp_command c;
		__le32 number;
		__le16 param[4];
		u8 raw[12];
		unsigned long flags;
		unsigned int i;

		if (copy_from_user(&c, up, sizeof(c)))
			return -EFAULT;
		number = cpu_to_le32(c.number);
		for (i = 0; i < ARRAY_SIZE(param); i++)
			param[i] = cpu_to_le16(c.param[i]);
		memcpy(raw, &number, sizeof(number));
		memcpy(raw + sizeof(number), param, sizeof(param));
		mutex_lock(&g->lock);
		if (!g->st.running) {
			ret = -ENXIO;
		} else {
			spin_lock_irqsave(&g->qlock, flags);
			ret = gd_command_put(&g->hw, raw) ? 0 : -EAGAIN;
			spin_unlock_irqrestore(&g->qlock, flags);
		}
		mutex_unlock(&g->lock);
		return ret;
	}
	case GSMDSP_IOC_STATUS: {
		struct gsmdsp_status st;

		gdsp_status(g, &st);
		return copy_to_user(up, &st, sizeof(st)) ? -EFAULT : 0;
	}
	case GSMDSP_IOC_FRAMES: {
		struct gsmdsp_frames *f = memdup_user(up, sizeof(*f));

		if (IS_ERR(f))
			return PTR_ERR(f);
		mutex_lock(&g->lock);
		ret = gdsp_frames(g, f);
		mutex_unlock(&g->lock);
		if (!ret && put_user(f->written, &((struct gsmdsp_frames __user *)up)->written))
			ret = -EFAULT;
		kfree(f);
		return ret;
	}
	}
	return -ENOTTY;
}

static int gdsp_mmap(struct file *file, struct vm_area_struct *vma)
{
	struct gdsp *g = gdsp_of(file);
	unsigned long off;
	unsigned long len = vma->vm_end - vma->vm_start;
	resource_size_t phys;

	if (vma->vm_pgoff > (ULONG_MAX >> PAGE_SHIFT))
		return -EINVAL;
	off = vma->vm_pgoff << PAGE_SHIFT;

	if (off == GSMDSP_MMAP_DP) {
		/* the dual-port area does not start on a page: map its pages */
		phys = g->dp_phys & PAGE_MASK;
		if (len > PAGE_ALIGN((g->dp_phys & ~PAGE_MASK) + GSMDSP_DP_SIZE))
			return -EINVAL;
	} else if (off < GSMDSP_RAM_SIZE) {
		if (len > GSMDSP_RAM_SIZE - off)
			return -EINVAL;
		phys = g->ram_phys + off;
	} else {
		return -EINVAL;
	}
	/* the DSP reads and writes this memory behind the AP's caches */
	vma->vm_page_prot = pgprot_noncached(vma->vm_page_prot);
	vm_flags_set(vma, VM_IO | VM_DONTEXPAND | VM_DONTDUMP);
	return remap_pfn_range(vma, vma->vm_start, phys >> PAGE_SHIFT, len,
			       vma->vm_page_prot);
}

static const struct file_operations gdsp_fops = {
	.owner = THIS_MODULE,
	.open = gdsp_open,
	.release = gdsp_release,
	.read = gdsp_read,
	.write = gdsp_write,
	.poll = gdsp_poll,
	.unlocked_ioctl = gdsp_ioctl,
	.mmap = gdsp_mmap,
	.llseek = default_llseek,
};

static ssize_t state_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct gdsp *g = dev_get_drvdata(dev);
	struct gsmdsp_status st;

	gdsp_status(g, &st);
	return sysfs_emit(buf,
		"running %u image_bytes %u\n"
		"reset %#x (GSM DSP %s) vector %#x boot_enable %#x\n"
		"pmu power %#x sleep %#x ready_word %u\n"
		"mailbox from_dsp %u other %u sent %u busy %u\n"
		"responses %u lost %u frames %u refused %u\n"
		"FrameInst in %u out %u RespQ in %u out %u\n",
		st.running, st.image_bytes, st.reset_reg,
		st.reset_reg & GD_RST_GSM_DSP ? "held" : "released",
		st.boot_vector, st.boot_enable, st.pmu_power, st.pmu_sleep, st.ready,
		st.mbox_from_dsp, st.mbox_other, st.mbox_sent, st.mbox_busy,
		st.resp_read, st.resp_lost, st.frames_written, st.frames_refused,
		gd_dp_read(&g->hw, GD_FI_IN), gd_dp_read(&g->hw, GD_FI_OUT),
		gd_dp_read(&g->hw, GD_RQ_IN), gd_dp_read(&g->hw, GD_RQ_OUT));
}
static DEVICE_ATTR_RO(state);

static struct attribute *gdsp_attrs[] = {
	&dev_attr_state.attr,
	NULL
};
ATTRIBUTE_GROUPS(gdsp);

static int gdsp_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct resource *r;
	struct gdsp *g;
	int i, ret;

	g = devm_kzalloc(dev, sizeof(*g), GFP_KERNEL);
	if (!g)
		return -ENOMEM;
	g->dev = dev;
	mutex_init(&g->lock);
	spin_lock_init(&g->qlock);
	init_waitqueue_head(&g->wait);
	INIT_KFIFO(g->events);
	for (i = 0; i < GD_REGIONS; i++) {
		r = platform_get_resource(pdev, IORESOURCE_MEM, i);
		if (!r)
			return -ENODEV;
		/* the APB and PMU blocks are shared with the other itel drivers */
		g->hw.base[i] = devm_ioremap(dev, r->start, resource_size(r));
		if (!g->hw.base[i])
			return -ENOMEM;
		if (i == GD_RAM) {
			if (resource_size(r) < GSMDSP_RAM_SIZE)
				return -EINVAL;
			g->ram_phys = r->start;
		} else if (i == GD_DP) {
			g->dp_phys = r->start;
		}
	}
	platform_set_drvdata(pdev, g);

	g->irq_tx = platform_get_irq(pdev, 0);
	g->irq_rx = platform_get_irq(pdev, 1);
	if (g->irq_tx < 0 || g->irq_rx < 0)
		return -ENODEV;
	/* the mailbox lines are requested at open: mocord (/dev/mocirq, docs/modem.md)
	 * takes them when stock's own mailbox driver runs instead of this one */
	g->mbox_depth = (gd_r32(&g->hw, GD_MBO, GD_MB_FIFO_DEPTH) & 0xff) + 1;

	g->misc.minor = MISC_DYNAMIC_MINOR;
	g->misc.name = "gsmdsp";
	g->misc.fops = &gdsp_fops;
	g->misc.parent = dev;
	ret = misc_register(&g->misc);
	if (ret)
		return ret;
	dev_info(dev, "GSM DSP: reset %s, vector %#x, mailbox depth %u\n",
		 gd_r32(&g->hw, GD_APB, GD_APB_RST) & GD_RST_GSM_DSP ? "held" : "released",
		 gd_r32(&g->hw, GD_APB, GD_APB_GDSP_VECTOR), g->mbox_depth);
	return 0;
}

static void gdsp_remove(struct platform_device *pdev)
{
	struct gdsp *g = platform_get_drvdata(pdev);

	misc_deregister(&g->misc);
	mutex_lock(&g->lock);
	if (g->st.running)
		gdsp_stop(g);
	mutex_unlock(&g->lock);
}

static const struct of_device_id gdsp_of_match[] = {
	{ .compatible = "itel,ums9117-gsmdsp" },
	{ }
};
MODULE_DEVICE_TABLE(of, gdsp_of_match);

static struct platform_driver gdsp_driver = {
	.probe = gdsp_probe,
	.remove = gdsp_remove,
	.driver = {
		.name = "ums9117-gsmdsp",
		.of_match_table = gdsp_of_match,
		.dev_groups = gdsp_groups,
	},
};
module_platform_driver(gdsp_driver);

MODULE_DESCRIPTION("itel IT9220 (UMS9117) GSM DSP: firmware load, start, layer-1 queues");
MODULE_LICENSE("GPL");
