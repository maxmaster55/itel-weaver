// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220: the UMS9117 SPI-NAND controller (0x21a00000), for one job:
 * read, and later rewrite, the phone's own UserImg partition (OTA).
 *
 * /dev/userimg (ums9117-nand-uapi.h) reads UserImg as the stock firmware
 * does: physical blocks 0x160..0x1eb, a bad block replaced through the
 * stock bad-block map, 12-bit BCH in the controller. The register sequences
 * are the stock FDL2 loader's, checked write for write on the PC
 * (ums9117-nand-seq.h, src/re/nand_ota_check.py). docs/boot-flash-recovery.md.
 *
 * Safety, in layers:
 *  - probe maps the registers and allocates DMA memory, nothing else. The
 *    first hardware access is the first open of /dev/userimg.
 *  - the controller set-up (timings, clocks) is left as the stock kernel
 *    left it; the driver only switches the controller's AHB clock gate on
 *    around each operation, as stock does.
 *  - there is no write(2). Program and erase ioctls are compiled only with
 *    CONFIG_ITEL_UMS9117_NAND_WRITE (default n), and then work only while
 *    the parameter allow_write is 1, the chip is in the stock table, the
 *    stock format record says UserImg is 0x160..0x1eb, and no bad-block
 *    replacement touches that range.
 *  - under all of that, un_program_page() and un_erase_block() refuse any
 *    block outside 0x160..0x1eb before they touch a register. Nothing else
 *    in this driver sends a program or erase command. BOOT0/BOOT1,
 *    KernelImg (the hold-key recovery path), NV, the DSP images and the file
 *    system cannot be written through it.
 */
#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/fs.h>
#include <linux/io.h>
#include <linux/jiffies.h>
#include <linux/miscdevice.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/sched.h>
#include <linux/slab.h>
#include <linux/string.h>
#include <linux/uaccess.h>
#include <linux/unaligned.h>

#include "ums9117-nand-uapi.h"

struct un_hw {
	void __iomem *base;
};

static u32 un_r(struct un_hw *hw, u32 off)
{
	return readl(hw->base + off);
}

static void un_w(struct un_hw *hw, u32 off, u32 v)
{
	writel(v, hw->base + off);
}

static unsigned long un_ms(void)
{
	return jiffies_to_msecs(jiffies);
}

#include "ums9117-nand-seq.h"

/* AHB enable (0x20e00000): +0x1000 sets, +0x2000 clears; bit 9 = NAND */
#define AHB_EB_SET	0x1000
#define AHB_EB_CLR	0x2000
#define AHB_EB_NANDC	0x200

#define UN_DMA_SIZE	0x4000
#define UN_DMA_MAIN	0x0000		/* 2048 used, 8 KiB room */
#define UN_DMA_SPARE	0x2000
#define UN_DMA_ST	0x3000

#define VBM_VERSION	258
#define VBM_BOOTNUM	43
#define UI_ATTR		0x100
#define UI_PART_ID	4

static bool allow_write;
#ifdef CONFIG_ITEL_UMS9117_NAND_WRITE
module_param(allow_write, bool, 0644);
MODULE_PARM_DESC(allow_write, "1 = UserImg program/erase ioctls work (default 0)");
#endif

/* MID, DID and block count of every SPI entry of the stock table (FDL2 0x80110940) */
static const struct { u8 mid, did; u16 blocks; } un_chips[] = {
	{ 0xc8, 0xc1, 0x3ff }, { 0xc8, 0x21, 0x400 }, { 0xc8, 0x41, 0x400 },
	{ 0xc8, 0x81, 0x400 }, { 0xc8, 0xf4, 0x400 }, { 0xef, 0xba, 0x400 },
	{ 0xe5, 0x21, 0x400 }, { 0xba, 0x21, 0x400 }, { 0xc2, 0x90, 0x400 },
	{ 0xc8, 0x11, 0x400 }, { 0xa1, 0xa5, 0x400 }, { 0xa1, 0xc1, 0x400 },
	{ 0xcd, 0x61, 0x400 }, { 0xcd, 0x60, 0x200 },
};

struct un_dev {
	struct device *dev;
	struct un_hw hw;
	void __iomem *ahb;
	struct mutex lock;
	u8 *buf;
	dma_addr_t buf_dma;
	struct miscdevice misc;
	bool scanned;
	struct un_info info;		/* also the result of the scan */
	u8 page[UN_PAGE_BYTES];
};

static void un_clk(struct un_dev *d, bool on)
{
	writel(AHB_EB_NANDC, d->ahb + (on ? AHB_EB_SET : AHB_EB_CLR));
}

/* one physical page into d->buf; returns UN_* or the worst sector verdict < 0 */
static int un_read_phys(struct un_dev *d, u32 block, u32 page, int ecc,
			u8 verdict[2])
{
	u16 *st = (u16 *)(d->buf + UN_DMA_ST);
	int rc, i, worst = 0;

	memset(d->buf + UN_DMA_ST, 0, 16);
	un_clk(d, true);
	rc = un_read_page(&d->hw, block << UN_PPB_SHIFT | page,
			  d->buf_dma + UN_DMA_MAIN, d->buf_dma + UN_DMA_SPARE,
			  d->buf_dma + UN_DMA_ST, ecc, 0);
	un_clk(d, false);
	d->info.last_rc = rc;
	if (rc)
		return -rc;
	d->info.pages_read++;
	for (i = 0; i < UN_SPP; i++) {
		int v = ecc ? un_sect_result(st[i]) : UN_SECT_OK;

		verdict[i] = v;
		if (v == UN_SECT_REFRESH)
			d->info.sect_refresh++;
		else if (v == UN_SECT_ERASED)
			d->info.sect_erased++;
		else if (v == UN_SECT_UNCORR)
			d->info.sect_uncorr++;
		if (v == UN_SECT_UNCORR)
			worst = v;
	}
	return worst == UN_SECT_UNCORR ? -UN_E_UNCORR : 0;
}

static int un_rc_errno(int rc)
{
	switch (rc) {
	case 0: return 0;
	case -UN_E_TIMEOUT: return -ETIMEDOUT;
	case -UN_E_UNCORR: return -EBADMSG;
	case -UN_E_RANGE: return -EPERM;
	default: return -EIO;
	}
}

/* the stock format record: newest VBM_BOOT in the top boot_num blocks */
static void un_scan(struct un_dev *d)
{
	struct un_info *in = &d->info;
	u8 *m = d->buf + UN_DMA_MAIN;
	u8 v[2];
	u32 blk, pg, i;
	u8 a0, b0, c0;
	int rc;

	in->boot_block = -1;
	un_clk(d, true);
	rc = un_read_id(&d->hw, &in->mid, &in->did);
	if (!rc)
		rc = un_get_feature(&d->hw, FEAT_PROT, &a0);
	if (!rc)
		rc = un_get_feature(&d->hw, FEAT_CFG, &b0);
	if (!rc)
		rc = un_get_feature(&d->hw, FEAT_STATUS, &c0);
	un_clk(d, false);
	in->last_rc = rc;
	if (rc) {
		dev_err(d->dev, "read id/features: controller result %d\n", rc);
		return;
	}
	in->feat_a0 = a0;
	in->feat_b0 = b0;
	in->feat_c0 = c0;
	for (i = 0; i < ARRAY_SIZE(un_chips); i++)
		if (un_chips[i].mid == in->mid && un_chips[i].did == in->did) {
			in->chip_known = 1;
			in->blocks = un_chips[i].blocks;
		}
	dev_info(d->dev, "SPI NAND id %02x %02x (%s), features a0=%02x b0=%02x c0=%02x\n",
		 in->mid, in->did, in->chip_known ? "stock table" : "NOT in the stock table",
		 a0, b0, c0);
	if (!in->chip_known || in->blocks < 0x3ff)
		return;

	for (blk = in->blocks - 1; blk >= in->blocks - VBM_BOOTNUM && in->boot_block < 0; blk--) {
		for (pg = 0; pg < UN_PPB; pg++) {
			if (un_read_phys(d, blk, pg, 1, v) || v[0] == UN_SECT_ERASED)
				continue;
			if (memcmp(m, "VBM_BOOT", 8))
				continue;
			in->boot_block = blk;
			in->boot_page = pg;
			break;
		}
		cond_resched();
	}
	if (in->boot_block < 0) {
		dev_err(d->dev, "no VBM_BOOT record in blocks %#x..%#x\n",
			in->blocks - VBM_BOOTNUM, in->blocks - 1);
		return;
	}
	in->version = get_unaligned_le32(m + 8);
	in->boot_num = get_unaligned_le16(m + 12);
	in->map0 = get_unaligned_le16(m + 18);
	in->map1 = get_unaligned_le16(m + 20);
	in->nparts = get_unaligned_le16(m + 22);
	for (i = 0; i < in->nparts && 24 + 10 * (i + 1) <= UN_PAGE_BYTES; i++) {
		const u8 *e = m + 24 + 10 * i;

		if (get_unaligned_le32(e) != UI_PART_ID)
			continue;
		in->ui_attr = get_unaligned_le16(e + 4);
		in->ui_start = get_unaligned_le16(e + 6);
		in->ui_end = get_unaligned_le16(e + 8);
	}
	in->layout_ok = in->version == VBM_VERSION && in->boot_num == VBM_BOOTNUM &&
		in->ui_attr == UI_ATTR && in->ui_start == UN_UI_FIRST &&
		(in->ui_end == UN_UI_LAST || in->ui_end == UN_UI_LAST + 1);
	dev_info(d->dev, "VBM_BOOT at %#x/%u: v%u, %u boot blocks, map %#x/%#x, %u parts, UserImg %#x..%#x attr %#x: %s\n",
		 in->boot_block, in->boot_page, in->version, in->boot_num, in->map0,
		 in->map1, in->nparts, in->ui_start, in->ui_end, in->ui_attr,
		 in->layout_ok ? "as expected" : "UNEXPECTED, writes refused");

	/* bad-block map: newest page of either map block, higher sequence number wins */
	{
		u32 maps[2] = { in->map0, in->map1 };
		int best_sn = -1, k;

		for (k = 0; k < 2; k++) {
			if (maps[k] >= in->blocks)
				continue;
			for (pg = 0; pg < UN_PPB; pg++) {
				u32 n, sn;

				if (un_read_phys(d, maps[k], pg, 1, v))
					continue;
				if (v[0] == UN_SECT_ERASED || memcmp(m, "_MAP", 4))
					break;
				if (get_unaligned_le32(m + 4) != VBM_VERSION)
					continue;
				sn = get_unaligned_le16(m + 8);
				n = get_unaligned_le16(m + 10);
				if (n > UN_MAX_REMAP || 12 + 4 * n > UN_PAGE_BYTES)
					continue;
				if ((int)sn < best_sn)
					continue;
				best_sn = sn;
				in->map_sn = sn;
				in->nremap = n;
				for (i = 0; i < n; i++) {
					in->remap[i][0] = get_unaligned_le16(m + 12 + 4 * i);
					in->remap[i][1] = get_unaligned_le16(m + 14 + 4 * i);
				}
			}
		}
		in->ui_remapped = 0;
		for (i = 0; i < in->nremap; i++) {
			if ((in->remap[i][0] >= UN_UI_FIRST && in->remap[i][0] <= UN_UI_LAST) ||
			    (in->remap[i][1] >= UN_UI_FIRST && in->remap[i][1] <= UN_UI_LAST))
				in->ui_remapped++;
		}
		dev_info(d->dev, "bad-block map: %s, sn %u, %u replaced block(s), %u in UserImg\n",
			 best_sn < 0 ? "none found" : "found", in->map_sn, in->nremap,
			 in->ui_remapped);
	}
}

static int un_ensure_scanned(struct un_dev *d)
{
	if (!d->scanned) {
		un_scan(d);
		d->scanned = true;
	}
	return 0;
}

/* physical block for UserImg block n (stock: bad block -> replacement) */
static u32 un_ui_phys(struct un_dev *d, u32 n)
{
	u32 phys = UN_UI_FIRST + n, i;

	for (i = 0; i < d->info.nremap; i++)
		if (d->info.remap[i][0] == phys)
			return d->info.remap[i][1];
	return phys;
}

static bool un_write_ok(struct un_dev *d)
{
	return IS_ENABLED(CONFIG_ITEL_UMS9117_NAND_WRITE) && allow_write &&
		d->scanned && d->info.chip_known && d->info.layout_ok &&
		d->info.boot_block >= 0 && d->info.ui_remapped == 0;
}

static ssize_t un_read(struct file *f, char __user *ubuf, size_t len, loff_t *ppos)
{
	struct un_dev *d = container_of(f->private_data, struct un_dev, misc);
	loff_t pos = *ppos;
	ssize_t done = 0;
	u8 v[2];
	int rc = 0;

	if (pos >= UN_UI_BYTES)
		return 0;
	len = min_t(loff_t, len, UN_UI_BYTES - pos);
	if (mutex_lock_interruptible(&d->lock))
		return -EINTR;
	un_ensure_scanned(d);
	while (len) {
		u32 page = pos / UN_PAGE_BYTES, off = pos % UN_PAGE_BYTES;
		u32 n = min_t(size_t, len, UN_PAGE_BYTES - off);
		u32 blk = un_ui_phys(d, page / UN_PPB);

		rc = un_read_phys(d, blk, page % UN_PPB, 1, v);
		if (rc) {
			dev_err(d->dev, "UserImg page %#x (block %#x): result %d\n",
				page, blk, -rc);
			rc = un_rc_errno(rc);
			break;
		}
		if (copy_to_user(ubuf + done, d->buf + UN_DMA_MAIN + off, n)) {
			rc = -EFAULT;
			break;
		}
		done += n;
		pos += n;
		len -= n;
		if (fatal_signal_pending(current))
			break;
		cond_resched();
	}
	mutex_unlock(&d->lock);
	*ppos = pos;
	return done ? done : rc;
}

static loff_t un_llseek(struct file *f, loff_t off, int whence)
{
	return fixed_size_llseek(f, off, whence, UN_UI_BYTES);
}

#ifdef CONFIG_ITEL_UMS9117_NAND_WRITE
static int un_ioc_erase(struct un_dev *d, struct un_erase *e)
{
	u32 phys;
	u8 st, v[2];
	int rc;

	if (!un_write_ok(d))
		return -EPERM;
	if (e->ui_block >= UN_UI_BLOCKS)
		return -EINVAL;
	phys = un_ui_phys(d, e->ui_block);
	if (phys != UN_UI_FIRST + e->ui_block)
		return -EPERM;		/* remapped: not handled, refuse */
	/* the factory/stock bad-block marker of page 0 sector 0 must say good */
	rc = un_read_phys(d, phys, 0, 0, v);
	if (rc)
		return un_rc_errno(rc);
	if (d->buf[UN_DMA_SPARE] != 0xff) {
		dev_err(d->dev, "block %#x: bad-block marker %#x, refused\n",
			phys, d->buf[UN_DMA_SPARE]);
		return -EPERM;
	}
	un_clk(d, true);
	rc = un_erase_block(&d->hw, phys, &st);
	un_clk(d, false);
	e->status = st;
	d->info.last_rc = rc;
	if (rc) {
		dev_err(d->dev, "erase block %#x: result %d status %#x\n", phys, rc, st);
		return un_rc_errno(-rc);
	}
	d->info.blocks_erased++;
	return 0;
}

static int un_ioc_program(struct un_dev *d, struct un_program *p)
{
	u32 phys;
	u8 st, v[2];
	int rc;

	if (!un_write_ok(d))
		return -EPERM;
	if (p->ui_block >= UN_UI_BLOCKS || p->page >= UN_PPB)
		return -EINVAL;
	phys = un_ui_phys(d, p->ui_block);
	if (phys != UN_UI_FIRST + p->ui_block)
		return -EPERM;
	if (copy_from_user(d->page, u64_to_user_ptr(p->main), UN_PAGE_BYTES))
		return -EFAULT;
	memcpy(d->buf + UN_DMA_MAIN, d->page, UN_PAGE_BYTES);
	un_fill_spare(d->buf + UN_DMA_SPARE);
	un_clk(d, true);
	rc = un_program_page(&d->hw, phys << UN_PPB_SHIFT | p->page,
			     d->buf_dma + UN_DMA_MAIN, d->buf_dma + UN_DMA_SPARE,
			     d->buf_dma + UN_DMA_ST);
	if (!rc)
		rc = un_status(&d->hw, &st);
	un_clk(d, false);
	d->info.last_rc = rc;
	if (rc) {
		dev_err(d->dev, "program %#x/%u: result %d\n", phys, p->page, rc);
		return un_rc_errno(-rc);
	}
	d->info.pages_programmed++;
	/* read back with ECC and compare */
	rc = un_read_phys(d, phys, p->page, 1, v);
	if (rc)
		return un_rc_errno(rc);
	if (memcmp(d->buf + UN_DMA_MAIN, d->page, UN_PAGE_BYTES)) {
		dev_err(d->dev, "program %#x/%u: read-back differs\n", phys, p->page);
		return -EIO;
	}
	return 0;
}
#endif

static long un_ioctl(struct file *f, unsigned int cmd, unsigned long arg)
{
	struct un_dev *d = container_of(f->private_data, struct un_dev, misc);
	void __user *up = (void __user *)arg;
	long rc = 0;

	if (mutex_lock_interruptible(&d->lock))
		return -EINTR;
	un_ensure_scanned(d);
	switch (cmd) {
	case UN_IOC_INFO:
		d->info.write_built = IS_ENABLED(CONFIG_ITEL_UMS9117_NAND_WRITE);
		d->info.write_allowed = un_write_ok(d);
		if (copy_to_user(up, &d->info, sizeof(d->info)))
			rc = -EFAULT;
		break;
	case UN_IOC_RESCAN:
		d->scanned = false;
		un_ensure_scanned(d);
		break;
	case UN_IOC_RAWPAGE: {
		struct un_rawpage r;
		u16 *st = (u16 *)(d->buf + UN_DMA_ST);

		if (copy_from_user(&r, up, sizeof(r))) {
			rc = -EFAULT;
			break;
		}
		if (!d->info.chip_known || r.block >= d->info.blocks || r.page >= UN_PPB) {
			rc = -EINVAL;
			break;
		}
		r.rc = -un_read_phys(d, r.block, r.page, !!r.ecc, r.verdict);
		r.st[0] = st[0];
		r.st[1] = st[1];
		if ((r.main && copy_to_user(u64_to_user_ptr(r.main), d->buf + UN_DMA_MAIN,
					    UN_PAGE_BYTES)) ||
		    (r.spare && copy_to_user(u64_to_user_ptr(r.spare), d->buf + UN_DMA_SPARE,
					     UN_SPARE_BYTES)) ||
		    copy_to_user(up, &r, sizeof(r)))
			rc = -EFAULT;
		break;
	}
#ifdef CONFIG_ITEL_UMS9117_NAND_WRITE
	case UN_IOC_ERASE: {
		struct un_erase e;

		if (copy_from_user(&e, up, sizeof(e))) {
			rc = -EFAULT;
			break;
		}
		rc = un_ioc_erase(d, &e);
		if (copy_to_user(up, &e, sizeof(e)))
			rc = rc ?: -EFAULT;
		break;
	}
	case UN_IOC_PROGRAM: {
		struct un_program p;

		if (copy_from_user(&p, up, sizeof(p))) {
			rc = -EFAULT;
			break;
		}
		rc = un_ioc_program(d, &p);
		break;
	}
#endif
	default:
		rc = -ENOTTY;
	}
	mutex_unlock(&d->lock);
	return rc;
}

static int un_open(struct inode *inode, struct file *f)
{
	if (!capable(CAP_SYS_RAWIO))
		return -EPERM;
	if (f->f_mode & FMODE_WRITE)
		return -EPERM;		/* no write(2); ioctls work on a read-only fd */
	return 0;
}

static const struct file_operations un_fops = {
	.owner = THIS_MODULE,
	.open = un_open,
	.read = un_read,
	.llseek = un_llseek,
	.unlocked_ioctl = un_ioctl,
};

static void __iomem *un_map(struct platform_device *pdev, int i)
{
	struct resource *r = platform_get_resource(pdev, IORESOURCE_MEM, i);

	if (!r)
		return IOMEM_ERR_PTR(-EINVAL);
	/* plain ioremap, no request: the AHB block is shared with other drivers */
	return devm_ioremap(&pdev->dev, r->start, resource_size(r)) ?: IOMEM_ERR_PTR(-ENOMEM);
}

static int un_probe(struct platform_device *pdev)
{
	struct un_dev *d;
	int rc;

	BUILD_BUG_ON(UN_UI_BLOCKS != UN_UI_NBLOCKS);
	BUILD_BUG_ON(UN_UI_FIRST != UN_UI_START_BLOCK);
	BUILD_BUG_ON(UN_UI_BLOCKS * UN_BLOCK != 0x1180000);
	d = devm_kzalloc(&pdev->dev, sizeof(*d), GFP_KERNEL);
	if (!d)
		return -ENOMEM;
	d->dev = &pdev->dev;
	mutex_init(&d->lock);
	d->hw.base = un_map(pdev, 0);
	d->ahb = un_map(pdev, 1);
	if (IS_ERR(d->hw.base) || IS_ERR(d->ahb))
		return -ENOMEM;
	rc = dma_set_mask_and_coherent(&pdev->dev, DMA_BIT_MASK(32));
	if (rc)
		return rc;
	d->buf = dmam_alloc_coherent(&pdev->dev, UN_DMA_SIZE, &d->buf_dma, GFP_KERNEL);
	if (!d->buf)
		return -ENOMEM;
	d->misc.minor = MISC_DYNAMIC_MINOR;
	d->misc.name = "userimg";
	d->misc.fops = &un_fops;
	d->misc.mode = 0400;
	rc = misc_register(&d->misc);
	if (rc)
		return rc;
	platform_set_drvdata(pdev, d);
	dev_info(&pdev->dev, "/dev/userimg: UserImg blocks %#x..%#x, read only%s; hardware untouched until first open\n",
		 UN_UI_FIRST, UN_UI_LAST,
		 IS_ENABLED(CONFIG_ITEL_UMS9117_NAND_WRITE) ?
		 " (write ioctls built, allow_write=0)" : "");
	return 0;
}

static void un_remove(struct platform_device *pdev)
{
	struct un_dev *d = platform_get_drvdata(pdev);

	misc_deregister(&d->misc);
}

static const struct of_device_id un_of[] = {
	{ .compatible = "itel,ums9117-nand" },
	{ }
};
MODULE_DEVICE_TABLE(of, un_of);

static struct platform_driver un_driver = {
	.probe = un_probe,
	.remove = un_remove,
	.driver = {
		.name = "ums9117-nand",
		.of_match_table = un_of,
	},
};
module_platform_driver(un_driver);

MODULE_DESCRIPTION("itel IT9220 SPI NAND: UserImg read (and gated rewrite) for OTA");
MODULE_LICENSE("GPL");
