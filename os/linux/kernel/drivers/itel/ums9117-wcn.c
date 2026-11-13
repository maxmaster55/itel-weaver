// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220: Unisoc Marlin2 Wi-Fi/Bluetooth/FM chip on SDIO1, stage 1.
 *
 * This is NOT a Wi-Fi driver yet. It does the first part of what the stock
 * firmware does when Wi-Fi, Bluetooth or FM is switched on, so that one
 * phone boot answers "is the chip there and does it take its firmware":
 *
 *   1. SDIO function 1 on, 512-byte blocks, CCCR 0x1ca |= 3
 *      (stock sdiom_probe, UserImg 0x886968b2 and 0x88694694)
 *   2. read the chip id at 0x603003fc (marlin_get_wcn_chipid, 0x883a55bc)
 *   3. write the firmware (the phone's WCNCODE partition, 0x90c00 bytes,
 *      linked at address 0) to the chip's RAM from address 0
 *      (marlin_download_firmware, 0x883a5622), and read the start back
 *   4. start it: 0x60300150 |= 0x80000000, then clear bit 0 of the reset
 *      register 0x40060288 (marlin_start_run, 0x883a6aa2)
 *
 * The chip's memory is reached in "direct transfer" mode: the 32-bit
 * address goes to function 0 registers 0x15c..0x15f, then the data moves
 * through function 1 address 0x0f with an incrementing-address CMD53
 * (sdiom_dt_write 0x8869579e, sdiom_dt_read 0x88695b58).
 *
 * Still to do before any packet can move (docs/45): the calibration block
 * the stock code writes after the start, the "ready" notification on the
 * chip's interrupt line (GPIO 18), the packet mode (function 1 address
 * 0x20) with its headers, and the Wi-Fi command set on top.
 *
 * One difference from stock: the address is written with four CMD52 byte
 * writes, because Linux has no CMD53 for function 0. Stock uses one
 * 4-byte CMD53.
 *
 * Results: dmesg, and /sys/bus/sdio/devices/.../{chip_id,state}.
 */
#include <linux/delay.h>
#include <linux/firmware.h>
#include <linux/mmc/card.h>
#include <linux/mmc/host.h>
#include <linux/mmc/sdio_func.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/slab.h>
#include <linux/workqueue.h>

#define WCN_FIRMWARE		"itel/wcn.bin"
#define WCN_FW_SIZE		0x90c00u	/* what stock downloads */
#define WCN_CHUNK		8192u

#define F0_SYSADDR		0x15c		/* direct-transfer address, 4 bytes */
#define F0_INT_CTRL		0x1ca		/* stock sets bits 0 and 1 */
#define F1_DT_ADDR		0x0f

#define REG_CHIP_ID		0x603003fcu
#define REG_SDIO_PRIORITY	0x60300150u
#define REG_CP_RESET		0x40060288u
#define CP_START_ADDR		0u

static bool start = true;
module_param(start, bool, 0444);
MODULE_PARM_DESC(start, "Load and start the firmware (0: only read the chip id)");

struct wcn {
	struct sdio_func *func;
	struct work_struct work;
	u32 chip_id;
	const char *state;
	u8 *buf;		/* WCN_CHUNK bytes, DMA-safe */
};

/* The host must be claimed. */
static int wcn_set_addr(struct wcn *w, u32 addr)
{
	int i, ret = 0;

	for (i = 0; i < 4 && !ret; i++)
		sdio_f0_writeb(w->func, addr >> (8 * i), F0_SYSADDR + i, &ret);
	return ret;
}

static int wcn_dt_write(struct wcn *w, u32 addr, const void *data, size_t len)
{
	int ret;

	if (len > WCN_CHUNK)
		return -EINVAL;
	memcpy(w->buf, data, len);
	sdio_claim_host(w->func);
	ret = wcn_set_addr(w, addr);
	if (!ret)
		ret = sdio_memcpy_toio(w->func, F1_DT_ADDR, w->buf, len);
	sdio_release_host(w->func);
	return ret;
}

static int wcn_dt_read(struct wcn *w, u32 addr, void *data, size_t len)
{
	int ret;

	if (len > WCN_CHUNK)
		return -EINVAL;
	sdio_claim_host(w->func);
	ret = wcn_set_addr(w, addr);
	if (!ret)
		ret = sdio_memcpy_fromio(w->func, w->buf, F1_DT_ADDR, len);
	sdio_release_host(w->func);
	if (!ret)
		memcpy(data, w->buf, len);
	return ret;
}

static int wcn_read32(struct wcn *w, u32 addr, u32 *val)
{
	__le32 v;
	int ret = wcn_dt_read(w, addr, &v, sizeof(v));

	if (!ret)
		*val = le32_to_cpu(v);
	return ret;
}

static int wcn_write32(struct wcn *w, u32 addr, u32 val)
{
	__le32 v = cpu_to_le32(val);

	return wcn_dt_write(w, addr, &v, sizeof(v));
}

static int wcn_download(struct wcn *w, const struct firmware *fw)
{
	struct device *dev = &w->func->dev;
	size_t size = min_t(size_t, fw->size, WCN_FW_SIZE);
	size_t off, n;
	u8 head[64];
	int ret;

	for (off = 0; off < size; off += n) {
		n = min_t(size_t, size - off, WCN_CHUNK);
		ret = wcn_dt_write(w, CP_START_ADDR + off, fw->data + off, n);
		if (ret) {
			dev_err(dev, "firmware write failed at %zu: %d\n", off, ret);
			return ret;
		}
	}
	/* not in stock: one read back, so a dead link is not taken for a load */
	ret = wcn_dt_read(w, CP_START_ADDR, head, sizeof(head));
	if (ret) {
		dev_err(dev, "firmware read back failed: %d\n", ret);
		return ret;
	}
	if (memcmp(head, fw->data, sizeof(head))) {
		dev_err(dev, "firmware read back differs: %*ph\n", 16, head);
		return -EIO;
	}
	dev_info(dev, "firmware: %zu bytes written and the start read back\n", size);
	return 0;
}

static int wcn_start_run(struct wcn *w)
{
	struct device *dev = &w->func->dev;
	u32 v;
	int ret;

	ret = wcn_read32(w, REG_SDIO_PRIORITY, &v);
	if (!ret)
		ret = wcn_write32(w, REG_SDIO_PRIORITY, v | 0x80000000u);
	if (ret) {
		dev_err(dev, "SDIO priority register: %d\n", ret);
		return ret;
	}
	ret = wcn_read32(w, REG_CP_RESET, &v);
	if (ret) {
		dev_err(dev, "reset register read: %d\n", ret);
		return ret;
	}
	dev_info(dev, "reset register %08x, releasing the CPU\n", v);
	ret = wcn_write32(w, REG_CP_RESET, v & ~1u);
	if (ret)
		dev_err(dev, "reset register write: %d\n", ret);
	return ret;
}

static void wcn_work(struct work_struct *work)
{
	struct wcn *w = container_of(work, struct wcn, work);
	struct device *dev = &w->func->dev;
	const struct firmware *fw;
	int ret;
	u8 v;

	sdio_claim_host(w->func);
	ret = sdio_enable_func(w->func);
	if (!ret)
		ret = sdio_set_block_size(w->func, 512);
	if (!ret) {
		v = sdio_f0_readb(w->func, F0_INT_CTRL, &ret);
		if (!ret)
			sdio_f0_writeb(w->func, v | 3, F0_INT_CTRL, &ret);
	}
	sdio_release_host(w->func);
	if (ret) {
		dev_err(dev, "function 1 set-up failed: %d\n", ret);
		w->state = "SDIO set-up failed";
		return;
	}

	ret = wcn_read32(w, REG_CHIP_ID, &w->chip_id);
	if (ret) {
		dev_err(dev, "chip id read failed: %d\n", ret);
		w->state = "chip id read failed";
		return;
	}
	dev_info(dev, "Marlin2 chip id %08x\n", w->chip_id);
	w->state = "chip found";
	if (!start)
		return;

	ret = request_firmware(&fw, WCN_FIRMWARE, dev);
	if (ret) {
		dev_warn(dev, "no firmware %s (%d): put the phone's wcn.bin there\n",
			 WCN_FIRMWARE, ret);
		w->state = "chip found, no firmware file";
		return;
	}
	if (fw->size < 0x1000) {
		dev_err(dev, "firmware %s is only %zu bytes\n", WCN_FIRMWARE, fw->size);
		w->state = "chip found, bad firmware file";
		goto out;
	}
	ret = wcn_download(w, fw);
	if (ret) {
		w->state = "firmware download failed";
		goto out;
	}
	ret = wcn_start_run(w);
	w->state = ret ? "firmware loaded, start failed"
		       : "firmware started (no packet layer yet)";
out:
	release_firmware(fw);
}

static ssize_t chip_id_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct wcn *w = dev_get_drvdata(dev);

	return sysfs_emit(buf, "%08x\n", w->chip_id);
}
static DEVICE_ATTR_RO(chip_id);

static ssize_t state_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct wcn *w = dev_get_drvdata(dev);

	return sysfs_emit(buf, "%s\n", w->state);
}
static DEVICE_ATTR_RO(state);

static struct attribute *wcn_attrs[] = {
	&dev_attr_chip_id.attr,
	&dev_attr_state.attr,
	NULL
};
ATTRIBUTE_GROUPS(wcn);

static int wcn_probe(struct sdio_func *func, const struct sdio_device_id *id)
{
	struct device *host = mmc_dev(func->card->host);
	struct wcn *w;

	/* any SDIO card matches the table: take only the chip on SDIO1 */
	if (!host->of_node ||
	    !of_device_is_compatible(host->of_node, "itel,ums9117-sdio-wcn"))
		return -ENODEV;
	dev_info(&func->dev, "SDIO function %u, vendor %04x device %04x class %02x\n",
		 func->num, func->vendor, func->device, func->class);
	if (func->num != 1)
		return -ENODEV;

	w = devm_kzalloc(&func->dev, sizeof(*w), GFP_KERNEL);
	if (!w)
		return -ENOMEM;
	w->buf = devm_kmalloc(&func->dev, WCN_CHUNK, GFP_KERNEL);
	if (!w->buf)
		return -ENOMEM;
	w->func = func;
	w->state = "starting";
	INIT_WORK(&w->work, wcn_work);
	sdio_set_drvdata(func, w);
	/* the address registers are outside the range Linux lets a driver write */
	func->card->quirks |= MMC_QUIRK_LENIENT_FN0;
	schedule_work(&w->work);
	return 0;
}

static void wcn_remove(struct sdio_func *func)
{
	struct wcn *w = sdio_get_drvdata(func);

	cancel_work_sync(&w->work);
	sdio_claim_host(func);
	sdio_disable_func(func);
	sdio_release_host(func);
}

static const struct sdio_device_id wcn_ids[] = {
	{ SDIO_DEVICE(SDIO_ANY_ID, SDIO_ANY_ID) },
	{ }
};
MODULE_DEVICE_TABLE(sdio, wcn_ids);

static struct sdio_driver wcn_driver = {
	.name = "ums9117-wcn",
	.id_table = wcn_ids,
	.probe = wcn_probe,
	.remove = wcn_remove,
	.drv = {
		.dev_groups = wcn_groups,
	},
};
module_sdio_driver(wcn_driver);

MODULE_DESCRIPTION("itel IT9220 Marlin2 (Wi-Fi/BT/FM) bring-up over SDIO1");
MODULE_FIRMWARE(WCN_FIRMWARE);
MODULE_LICENSE("GPL");
