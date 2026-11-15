// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117): loudspeaker playback as an ALSA PCM.
 *
 *   card "IT9220", pcmC0D0p: S16_LE, mono, 8000..48000 Hz
 *
 * The sound path is the stock one (docs/42-linux-audio.md):
 *
 *   PCM buffer -> AP DMA (two channels, requests 30 and 29)
 *     -> VBC DA FIFOs 0x40021004 / 0x40021000
 *     -> codec digital part at 0x40000000 (sample rate, DAC enable, mute)
 *     -> SC2720 codec analog part over ADI (DAC, "lout" driver, speaker PA)
 *
 * Every register write below is one the stock KernelImg makes when it plays
 * PCM on the loudspeaker; src/re/audio_trace_emu.py prints that sequence
 * with the stock code addresses, and the comments name them. What is NOT
 * taken from stock is listed in docs/42: both DMA channels read the same
 * mono buffer (stock keeps one buffer per channel), a period is re-armed
 * from the interrupt handler, and the speaker gain default.
 *
 * FM radio (docs/58): the Marlin2 chip sends the radio's audio digitally to
 * the VBC, which feeds the same DAC and speaker path straight from that
 * input, with no DMA. Stock's ARMVB_FM_Play (UserImg 0x8868270e) opens the
 * audio device with flags 0xC0000080 instead of the PCM's 0xC0001000; the
 * DAI table sends bit 2 of that to the VBC set-up 0x81809914. Writing a
 * sample rate (or 1) to the sysfs file "fm" sets that path up with the
 * speaker on, "0" turns it off. While it is on the PCM cannot be opened.
 */
#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/interrupt.h>
#include <linux/io.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <sound/core.h>
#include <sound/initval.h>
#include <sound/pcm.h>
#include <sound/pcm_params.h>

#include "ums9117-adi.h"

/*
 * Speaker gain field (ANA_CDC4 bits 15:12). Stock takes it from the audio
 * calibration data (codec ioctl 1, 0x812c3184: 0, 5, 10 or 15) and writes 15
 * when it mutes the speaker, so 15 is taken to be the quietest step. The
 * value for "loud" is not proven: change it here or in sysfs (spk_gain).
 */
static unsigned int spk_gain = 5;
module_param(spk_gain, uint, 0644);
MODULE_PARM_DESC(spk_gain, "Speaker gain code 0..15 (ANA_CDC4 15:12; 15 = stock mute value)");

/*
 * Speaker PA set-up byte of stock sprd PA function 0x812c3450 (from the
 * calibration data, codec ioctl 8): bits 2:0 -> ANA_PMU5 11:9, bit 3 ->
 * ANA_PMU4 bit 7 (and then bits 7:5 -> ANA_PMU4 10:8), bit 4 -> ANA_PMU5
 * bit 14. The phone's own value is not known, so by default these fields
 * are left as the stock system set them before Linux started.
 */
static int pa_cfg = -1;
module_param(pa_cfg, int, 0644);
MODULE_PARM_DESC(pa_cfg, "Speaker PA set-up byte (-1 = leave the PMIC fields as found)");

/*
 * DAC rate for the FM path when "1" is written to sysfs "fm". Stock passes
 * the FM device's rate to ARMVB_FM_Play; which one it is was not found, so
 * 48000 is a guess (wrong pitch = wrong rate: write 44100 or 32000).
 */
static unsigned int fm_rate = 48000;
module_param(fm_rate, uint, 0644);
MODULE_PARM_DESC(fm_rate, "DAC sample rate of the FM radio path");

/* APB (0x402e0000): +0x1000 sets bits, +0x2000 clears them */
#define APB_EB			0x0000
#define APB_RST			0x0008
#define APB_VBC_CTL		0x0020		/* bits 19:18: who drives the VBC */
#define APB_SET			0x1000
#define APB_CLR			0x2000
#define APB_EB_AUD		0x00060000u	/* codec digital part + its interface */
#define APB_EB_VBC		0x00080000u
#define APB_RST_AUD		0x000c0000u
#define APB_RST_VBC		0x00100000u
#define APB_VBC_AP		0x000c0000u

/* AHB (0x20e00000) */
#define AHB_EB_SET		0x1000
#define AHB_EB_DMA		0x20u

/* VBC (0x40020000) */
#define VBC_CTL			0x00	/* bits 0,1: DA0/DA1 on */
#define VBC_FIFO_CTL		0x18	/* 0,1: DA FIFO on; 8,9: DA DMA request on */
#define VBC_IIS_38		0x38
#define VBC_IIS_3C		0x3c
#define VBC_DA_PATH		0x40
#define VBC_AD_PATH		0x80
#define VBC_A0			0xa0
#define VBC_A4			0xa4
#define VBC_C8			0xc8
#define VBC_DA_LVL		0xe4	/* 8:0 full level, 17:9 empty level */
#define VBC_AD_LVL		0xec
#define VBC_FM			0xf8	/* FM input: 16 on, 14:13 both sides, 12:0 = 30 */
#define VBC_DA1_FIFO		0x1000
#define VBC_DA0_FIFO		0x1004
#define VBC_LVL_FULL		160u
#define VBC_LVL_EMPTY		80u

/* codec digital part (0x40000000) */
#define AUD_TOP			0x00	/* bit 0, 2: DAC left, right on */
#define AUD_08			0x08
#define AUD_DAC_CTL		0x0c	/* 3:0 rate, 9:4 = 11, 14 mute, 15 ramp */
#define AUD_10			0x10
#define AUD_14			0x14
#define AUD_SDM_L		0x38
#define AUD_SDM_H		0x3c
#define AUD_DAC_MUTE		0x4000u
#define AUD_DAC_RAMP		0x8000u

/* SC2720 over ADI: global, codec analog (ANA) and codec CFGA */
#define PMIC_MODULE_EN		0x40608c08u	/* bit 4: audio */
#define PMIC_CLK_EN		0x40608c0cu	/* bits 1:0: audio interface clocks */
#define PMIC_SOFT_RST		0x40608c14u
#define PMIC_RST_AUD		0x3100u
#define ANA(off)		(0x40608700u + (off))
#define ANA_PMU0		ANA(0x00)
#define ANA_PMU1		ANA(0x04)
#define ANA_PMU2		ANA(0x08)
#define ANA_PMU3		ANA(0x0c)
#define ANA_PMU4		ANA(0x10)
#define ANA_PMU5		ANA(0x14)
#define ANA_CLK0		ANA(0x18)
#define ANA_CDC1		ANA(0x20)
#define ANA_CDC2		ANA(0x24)	/* 0x2001: speaker "lout" driver */
#define ANA_CDC3		ANA(0x28)	/* 0x40: DAC to speaker switch */
#define ANA_CDC4		ANA(0x2c)	/* gains: speaker, earpiece, HP L, HP R */
#define ANA_3C			ANA(0x3c)
#define ANA_7C			ANA(0x7c)
#define CFGA_30			0x40608830u
#define CFGA_38			0x40608838u

/* AP DMA (0x20100000), the layout mainline's sprd-dma.c drives */
#define DMA_INT_MSK_STS		0x14
#define DMA_CHN(n)		(0x1000 + (n) * 0x40)
#define DMA_REQ_CID(req)	(0x2000 + ((req) - 1) * 4)
#define DMA_REQ_MAX		38
#define DMA_CHANNELS		32
#define CHN_PAUSE		0x00
#define CHN_CFG			0x08
#define CHN_INTC		0x0c
#define CHN_SRC			0x10
#define CHN_DES			0x14
#define CHN_FRG_LEN		0x18
#define CHN_BLK_LEN		0x1c
#define CHN_TRSC_LEN		0x20
#define CHN_TRSF_STEP		0x24
#define CHN_FRAG_STEP		0x34
#define CHN_SRC_BLK_STEP	0x38
#define CHN_DES_BLK_STEP	0x3c
#define CHN_PAUSE_EN		0x1u
#define CHN_PAUSE_STS		0x4u
#define CHN_CFG_PRIO3		0x3000u
#define CHN_CFG_START		0x01000001u	/* enable, do not wait for the block end */
#define CHN_INT_EN		0x14u		/* transaction done + config error */
#define CHN_INT_TRSC		0x00040000u
#define CHN_INT_CFGERR		0x00100000u
#define CHN_INT_CLR		0x1f000000u
/* 16-bit source and destination, block request, destination fixed */
#define CHN_FRG_VBC		0x51300000u
#define DMA_BLOCK		320u		/* bytes per VBC request (stock) */
#define DMA_REQ_DA0		30
#define DMA_REQ_DA1		29

#define UAUD_BUF_MAX		(64 * 1024)

struct uaud {
	struct device *dev;
	void __iomem *vbc, *aud, *apb, *dma, *ahb;
	struct ums9117_adi adi;
	int adi_err;			/* first ADI error of a sequence */
	spinlock_t lock;		/* DMA state, against the interrupt */
	struct snd_card *card;
	struct snd_pcm_substream *ss;
	struct mutex pwr;		/* powered, fm, rate: PCM open/prepare/close and sysfs */
	bool fm;			/* powered for the FM radio, not the PCM */
	bool powered;			/* codec and VBC are set up */
	bool running;
	u32 buf_phys;
	unsigned int buf_bytes, period_bytes;
	unsigned int pos[2];		/* start of each channel's period */
	unsigned int rate;
	unsigned long irqs, cfg_errs, spurious;
};

/* DMA channel 0 feeds DA0 (0x40021004), channel 1 feeds DA1, as in stock */
static const struct {
	unsigned int req, fifo;
} uaud_chn[2] = {
	{ DMA_REQ_DA0, VBC_DA0_FIFO },
	{ DMA_REQ_DA1, VBC_DA1_FIFO },
};

/* stock table 0x8184f14c: the codec's DAC rate codes */
static const unsigned int uaud_rates[] = {
	8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000,
};

static const u8 uaud_rate_code[] = { 10, 9, 8, 7, 6, 5, 4, 3, 2, 1 };

static const struct snd_pcm_hw_constraint_list uaud_rate_list = {
	.count = ARRAY_SIZE(uaud_rates),
	.list = uaud_rates,
};

static void mm_update(void __iomem *reg, u32 clear, u32 set)
{
	writel_relaxed((readl_relaxed(reg) & ~clear) | set, reg);
}

/* ADI read-modify-write; the first error of a sequence is kept in adi_err */
static void aupd(struct uaud *a, u32 reg, u32 clear, u32 set)
{
	int ret;

	if (a->adi_err)
		return;
	ret = ums9117_adi_update(&a->adi, reg, clear, set);
	if (ret) {
		a->adi_err = ret;
		dev_err(a->dev, "ADI %#x: %d\n", reg, ret);
	}
}

static void apulse(struct uaud *a, u32 reg, u32 bit)
{
	aupd(a, reg, 0, bit);
	aupd(a, reg, bit, 0);
}

/* --- VBC (stock audio_dai_vbc.c and the VBC phy at 0x81812e74..) --- */

static void uaud_vbc_levels(struct uaud *a, unsigned int reg)
{
	mm_update(a->vbc + reg, 0x3ffff, VBC_LVL_EMPTY << 9 | VBC_LVL_FULL);
}

static void uaud_vbc_fill(struct uaud *a, unsigned int pairs);

static void uaud_vbc_open(struct uaud *a, bool fm)
{
	void __iomem *v = a->vbc;

	/* dai init 0x81809ab4 -> 0x8181339c: AP drives the VBC, clock, reset */
	writel_relaxed(APB_VBC_AP, a->apb + APB_CLR + APB_VBC_CTL);
	writel_relaxed(APB_EB_VBC, a->apb + APB_SET + APB_EB);
	writel_relaxed(APB_RST_VBC, a->apb + APB_SET + APB_RST);
	udelay(10);
	writel_relaxed(APB_RST_VBC, a->apb + APB_CLR + APB_RST);
	mm_update(v + VBC_IIS_3C, 0x1c0, 0);
	mm_update(v + VBC_IIS_3C, 0x7, 0);

	/* dai open 0x81809b18, DAC path: 0x81809914 -> 0x818133de */
	mm_update(v + VBC_C8, 0, 0x2);
	mm_update(v + VBC_C8, 0, 0x1);
	mm_update(v + VBC_CTL, 0, 0x1);
	mm_update(v + VBC_CTL, 0, 0x2);
	mm_update(v + VBC_IIS_38, 0x3, 0);
	mm_update(v + VBC_IIS_3C, 0x100000, 0);
	uaud_vbc_levels(a, VBC_DA_LVL);
	mm_update(v + VBC_C8, 0, 0x20);
	mm_update(v + VBC_C8, 0, 0x10);
	mm_update(v + VBC_AD_PATH, 0xf, 0);
	mm_update(v + VBC_IIS_3C, 0x40000, 0);
	mm_update(v + VBC_IIS_38, 0x30, 0);
	uaud_vbc_levels(a, VBC_AD_LVL);
	if (!fm) {
		mm_update(v + VBC_DA_PATH, 0xf, 0);
		mm_update(v + VBC_IIS_3C, 0x7, 0);
		mm_update(v + VBC_FIFO_CTL, 0, 0x1);
		mm_update(v + VBC_FIFO_CTL, 0, 0x2);
		return;
	}
	/*
	 * FM (0x81809914, DAI path bit 2, trace "fm" of audio_trace_emu.py):
	 * interface mode 2, the FM input on, the DA path fed from it, DA FIFOs
	 * on without DMA requests, 64 zero pairs.
	 */
	mm_update(v + VBC_IIS_3C, 0x7, 0x2);		/* 0x81813370(2) */
	mm_update(v + VBC_FM, 0, 0x2000);		/* 0x818131f4(1, 8) */
	mm_update(v + VBC_FM, 0, 0x4000);
	mm_update(v + VBC_FM, 0, 0x10000);		/* 0x8181326c(1) */
	mm_update(v + VBC_FM, 0x1fff, 30);		/* 0x81813276(30) */
	mm_update(v + VBC_DA_PATH, 0, 0x100);		/* 0x818132aa(1) */
	mm_update(v + VBC_DA_PATH, 0x3, 0x1);		/* 0x818132b6(1, 8) */
	mm_update(v + VBC_DA_PATH, 0xc, 0x4);
	mm_update(v + VBC_FIFO_CTL, 0, 0x1);		/* 0x8181306c(1) */
	mm_update(v + VBC_FIFO_CTL, 0, 0x2);
	uaud_vbc_fill(a, 0x40);
}

static void uaud_vbc_fill(struct uaud *a, unsigned int pairs)
{
	while (pairs--) {
		writel_relaxed(0, a->vbc + VBC_DA1_FIFO);
		writel_relaxed(0, a->vbc + VBC_DA0_FIFO);
	}
}

/* dai close 0x81809bcc -> 0x81813474, 0x818133ca */
static void uaud_vbc_close(struct uaud *a)
{
	void __iomem *v = a->vbc;

	if (a->fm) {
		/* 0x81809914(.., 0): FM input off, DA path and interface back */
		mm_update(v + VBC_DA_PATH, 0x100, 0);
		mm_update(v + VBC_FM, 0x10000, 0);
		mm_update(v + VBC_DA_PATH, 0xf, 0);
		mm_update(v + VBC_IIS_3C, 0x7, 0);
	}

	mm_update(v + VBC_DA_PATH, 0xf, 0);
	mm_update(v + VBC_C8, 0x3, 0);
	mm_update(v + VBC_CTL, 0, 0x30);
	mm_update(v + VBC_CTL, 0, 0x100000);
	mm_update(v + VBC_C8, 0x30, 0);
	mm_update(v + VBC_A0, 0x5, 0);
	mm_update(v + VBC_A4, 0, 0x5);
	mm_update(v + VBC_FIFO_CTL, 0x3303, 0);
	uaud_vbc_fill(a, 320);
	mm_update(v + VBC_AD_PATH, 0xf, 0);
	writel_relaxed(APB_RST_VBC, a->apb + APB_SET + APB_RST);
	udelay(10);
	writel_relaxed(APB_RST_VBC, a->apb + APB_CLR + APB_RST);
	mm_update(v + VBC_IIS_3C, 0x1c7, 0);
}

/* --- codec (stock sprd_codec_state_v0.c and the SC2720 layer) --- */

static void uaud_speaker_gain(struct uaud *a)
{
	aupd(a, ANA_CDC4, 0xf000, (spk_gain & 0xf) << 12);
}

static int uaud_codec_on(struct uaud *a, unsigned int rate_code)
{
	void __iomem *d = a->aud;

	a->adi_err = 0;

	/* state 1 (0x81813ed0): module on, reset the codec */
	aupd(a, PMIC_MODULE_EN, 0, 0x10);
	aupd(a, PMIC_SOFT_RST, 0, PMIC_RST_AUD);
	aupd(a, PMIC_SOFT_RST, PMIC_RST_AUD, 0);
	if (a->adi_err)
		return a->adi_err;
	writel_relaxed(APB_RST_AUD, a->apb + APB_SET + APB_RST);
	udelay(10);
	writel_relaxed(APB_RST_AUD, a->apb + APB_CLR + APB_RST);
	usleep_range(5000, 6000);

	/* digital part: clock, rate (0x812c3008), set-up (0x8184f09a) */
	writel_relaxed(APB_EB_AUD, a->apb + APB_SET + APB_EB);
	mm_update(d + AUD_14, 0, 0x8);
	mm_update(d + AUD_DAC_CTL, 0xf, rate_code);
	mm_update(d + AUD_TOP, 0xc0, 0);
	mm_update(d + AUD_08, 0x600, 0);
	mm_update(d + AUD_DAC_CTL, 0x3f0, 11 << 4);
	mm_update(d + AUD_DAC_CTL, 0x3c00, 0);
	writel_relaxed(0x100, d + AUD_10);
	writel_relaxed(0x8, d + AUD_14);

	/* analog part on: "__sprd_codec2720_ap_en 1" (0x81782b7e) */
	aupd(a, ANA_CLK0, 0, 0x4000);
	aupd(a, ANA_CLK0, 0, 0x1000);
	apulse(a, ANA_CLK0, 0x400);
	aupd(a, ANA_CLK0, 0, 0x200);
	aupd(a, ANA_CLK0, 0, 0x100);
	aupd(a, ANA_3C, 0, 0x40);
	apulse(a, ANA_3C, 0x20);
	apulse(a, ANA_3C, 0x01);
	aupd(a, ANA_7C, 0xff, 0x0d);
	aupd(a, CFGA_38, 0, 0x10);
	aupd(a, CFGA_38, 0, 0x02);
	aupd(a, CFGA_38, 0, 0x01);
	aupd(a, ANA_PMU0, 0, 0x1000);
	aupd(a, ANA_PMU0, 0, 0x0800);
	aupd(a, ANA_PMU0, 0, 0x0400);
	aupd(a, ANA_PMU0, 0x0004, 0);
	aupd(a, ANA_CDC1, 0x3000, 0);
	aupd(a, ANA_PMU0, 0, 0x2000);
	if (a->adi_err)
		return a->adi_err;
	usleep_range(5000, 6000);

	/* state 7 (0x8181511e): every output muted and off */
	aupd(a, ANA_CDC4, 0, 0xffff);
	aupd(a, ANA_CDC2, 0x2000, 0);
	aupd(a, ANA_CDC2, 0x0001, 0);
	aupd(a, ANA_CDC2, 0x0280, 0);
	aupd(a, ANA_CDC2, 0x0018, 0);
	aupd(a, ANA_CDC2, 0x0004, 0);
	aupd(a, ANA_CDC2, 0x0002, 0);
	aupd(a, ANA_PMU2, 0x0006, 0x0002);
	aupd(a, ANA_CDC3, 0x0080, 0);
	aupd(a, ANA_CDC2, 0x0020, 0);

	/* state 9 (0x81815136): interface clocks, DAC on */
	aupd(a, PMIC_CLK_EN, 0, 0x3);
	if (a->adi_err)
		return a->adi_err;
	writel_relaxed(0x9999, d + AUD_SDM_L);
	writel_relaxed(0x1, d + AUD_SDM_H);
	mm_update(d + AUD_TOP, 0, 0x1);
	mm_update(d + AUD_TOP, 0, 0x4);
	aupd(a, ANA_CLK0, 0, 0x200);
	aupd(a, ANA_CLK0, 0, 0x100);
	aupd(a, ANA_CDC1, 0x38, 0x10);
	aupd(a, ANA_CDC3, 0, 0x1000);
	aupd(a, CFGA_30, 0, 0x04);
	aupd(a, CFGA_30, 0, 0x10);

	/* state 3 (0x812c33a4): gain; microphone bias off (0x8178250c) */
	uaud_speaker_gain(a);
	aupd(a, ANA_PMU1, 0x7, 0x2);
	aupd(a, ANA_PMU0, 0, 0x0004);
	aupd(a, ANA_PMU0, 0x0400, 0);

	/*
	 * Speaker: "__sprd_codec_ap_lout 1" (0x8178317e), then the amplifier
	 * hook 0x80eb5782, which on this phone is the PMIC's own PA
	 * (gpio_prod id 0x1f -> 0x80eafd00 -> 0x812c3450).
	 */
	aupd(a, ANA_CDC2, 0, 0x2000);
	aupd(a, ANA_CDC2, 0, 0x0001);
	aupd(a, ANA_CDC1, 0x7, 0x2);
	aupd(a, ANA_CDC3, 0, 0x0800);
	aupd(a, ANA_PMU3, 0x380, 0);
	if (pa_cfg >= 0) {
		u32 c = pa_cfg;

		aupd(a, ANA_PMU5, 0x4000, c & 0x10 ? 0x4000 : 0);
		aupd(a, ANA_PMU4, 0x0080, c & 0x08 ? 0x0080 : 0);
		if (c & 0x08)
			aupd(a, ANA_PMU4, 0x0700, (c >> 5 & 7) << 8);
		aupd(a, ANA_PMU5, 0x0e00, (c & 7) << 9);
	}
	if (a->adi_err)
		return a->adi_err;
	msleep(20);
	aupd(a, ANA_CDC2, 0, 0x2000);
	aupd(a, ANA_CDC2, 0, 0x0001);
	usleep_range(10000, 12000);
	aupd(a, ANA_CDC3, 0, 0x0040);
	return a->adi_err;
}

/* The same steps backwards, as stock closes the path (states 12, 13, 9, 1). */
static void uaud_codec_off(struct uaud *a)
{
	void __iomem *d = a->aud;

	a->adi_err = 0;
	aupd(a, ANA_CDC3, 0x0040, 0);
	usleep_range(10000, 12000);
	aupd(a, ANA_CDC4, 0, 0xf000);
	aupd(a, ANA_CDC2, 0x2000, 0);
	aupd(a, ANA_CDC2, 0x0001, 0);

	/* DAC mute with its ramp; stock waits for interrupt 20, 600 ms at most */
	mm_update(d + AUD_DAC_CTL, 0, AUD_DAC_RAMP);
	mm_update(d + AUD_DAC_CTL, 0, AUD_DAC_MUTE);
	msleep(30);
	mm_update(d + AUD_TOP, 0x1, 0);
	mm_update(d + AUD_TOP, 0x4, 0);
	aupd(a, ANA_CLK0, 0x200, 0);
	aupd(a, ANA_CLK0, 0x100, 0);
	aupd(a, ANA_CDC3, 0x1000, 0);
	aupd(a, CFGA_30, 0x04, 0);
	aupd(a, CFGA_30, 0x10, 0);
	aupd(a, PMIC_CLK_EN, 0x3, 0);

	/* "__sprd_codec2720_ap_en 0" */
	aupd(a, ANA_CLK0, 0x4000, 0);
	aupd(a, ANA_CLK0, 0x1000, 0);
	apulse(a, ANA_CLK0, 0x400);
	aupd(a, ANA_CLK0, 0x0800, 0);
	aupd(a, ANA_3C, 0x40, 0);
	aupd(a, CFGA_38, 0x10, 0);
	aupd(a, CFGA_38, 0x02, 0);
	aupd(a, CFGA_38, 0x01, 0);
	aupd(a, ANA_PMU0, 0x1000, 0);
	aupd(a, ANA_PMU0, 0x0800, 0);
	aupd(a, ANA_PMU0, 0x2000, 0);
	writel_relaxed(APB_EB_AUD, a->apb + APB_CLR + APB_EB);
}

/* --- DMA (stock dma_phy.c 0x812a9698.., VBC use 0x81808dd4, 0x81813694) --- */

static void uaud_dma_int_clear(struct uaud *a, unsigned int ch)
{
	mm_update(a->dma + DMA_CHN(ch) + CHN_INTC, 0, CHN_INT_CLR);
}

/* One period from @pos of the buffer to the channel's FIFO; lock held. */
static void uaud_dma_arm(struct uaud *a, unsigned int ch)
{
	void __iomem *c = a->dma + DMA_CHN(ch);

	writel_relaxed(0, c + CHN_CFG);
	writel_relaxed(CHN_CFG_PRIO3, c + CHN_CFG);
	writel_relaxed(a->buf_phys + a->pos[ch], c + CHN_SRC);
	writel_relaxed(0x40020000u + uaud_chn[ch].fifo, c + CHN_DES);
	writel_relaxed(CHN_FRG_VBC | DMA_BLOCK, c + CHN_FRG_LEN);
	writel_relaxed(DMA_BLOCK, c + CHN_BLK_LEN);
	writel_relaxed(a->period_bytes, c + CHN_TRSC_LEN);
	writel_relaxed(2, c + CHN_TRSF_STEP);	/* source +2, FIFO fixed */
	writel_relaxed(0, c + CHN_FRAG_STEP);
	writel_relaxed(0, c + CHN_SRC_BLK_STEP);
	writel_relaxed(0, c + CHN_DES_BLK_STEP);
	uaud_dma_int_clear(a, ch);
	mm_update(c + CHN_CFG, 0, CHN_CFG_START);
}

/* stock 0x812a9b7e(chn, 0): pause, wait for it, disable; lock held */
static void uaud_dma_stop(struct uaud *a, unsigned int ch)
{
	void __iomem *c = a->dma + DMA_CHN(ch);
	unsigned int n;

	if (!(readl_relaxed(c + CHN_CFG) & 1))
		return;
	mm_update(c + CHN_PAUSE, 0, CHN_PAUSE_EN);
	for (n = 0; n < 2000; n++) {
		if (readl_relaxed(c + CHN_PAUSE) & CHN_PAUSE_STS)
			break;
		udelay(1);
	}
	mm_update(c + CHN_CFG, 1, 0);
	mm_update(c + CHN_PAUSE, CHN_PAUSE_EN, 0);
	uaud_dma_int_clear(a, ch);
}

/* stock _VBC_DMA_Open 0x81809592: clock, request routing, interrupts */
static void uaud_dma_open(struct uaud *a)
{
	unsigned int ch, req;

	writel_relaxed(AHB_EB_DMA, a->ahb + AHB_EB_SET);
	for (ch = 0; ch < 2; ch++) {
		/* no other request may still point at this channel */
		for (req = 1; req <= DMA_REQ_MAX; req++)
			if (readl_relaxed(a->dma + DMA_REQ_CID(req)) == ch + 1)
				writel_relaxed(0, a->dma + DMA_REQ_CID(req));
		uaud_dma_stop(a, ch);
		writel_relaxed(ch + 1, a->dma + DMA_REQ_CID(uaud_chn[ch].req));
		uaud_dma_int_clear(a, ch);
		writel_relaxed(CHN_INT_EN, a->dma + DMA_CHN(ch) + CHN_INTC);
	}
}

static void uaud_dma_close(struct uaud *a)
{
	unsigned int ch;

	for (ch = 0; ch < 2; ch++) {
		uaud_dma_stop(a, ch);
		writel_relaxed(0, a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
		writel_relaxed(0, a->dma + DMA_REQ_CID(uaud_chn[ch].req));
	}
}

static irqreturn_t uaud_irq(int irq, void *data)
{
	struct uaud *a = data;
	u32 pending = readl_relaxed(a->dma + DMA_INT_MSK_STS) & 0x3;
	bool elapsed = false;
	unsigned int ch;

	if (!pending)
		return IRQ_NONE;
	spin_lock(&a->lock);
	a->irqs++;
	for (ch = 0; ch < 2; ch++) {
		u32 st;

		if (!(pending & BIT(ch)))
			continue;
		st = readl_relaxed(a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
		if (st & CHN_INT_CFGERR)
			a->cfg_errs++;
		if (!(st & CHN_INT_TRSC))
			continue;
		if (!a->running) {
			a->spurious++;
			continue;
		}
		a->pos[ch] += a->period_bytes;
		if (a->pos[ch] >= a->buf_bytes)
			a->pos[ch] = 0;
		uaud_dma_arm(a, ch);
		if (ch == 0)
			elapsed = true;
	}
	spin_unlock(&a->lock);
	if (elapsed)
		snd_pcm_period_elapsed(a->ss);
	return IRQ_HANDLED;
}

/* --- PCM --- */

static const struct snd_pcm_hardware uaud_hw = {
	.info = SNDRV_PCM_INFO_INTERLEAVED | SNDRV_PCM_INFO_BLOCK_TRANSFER |
		SNDRV_PCM_INFO_MMAP | SNDRV_PCM_INFO_MMAP_VALID,
	.formats = SNDRV_PCM_FMTBIT_S16_LE,
	.rates = SNDRV_PCM_RATE_KNOT,
	.rate_min = 8000,
	.rate_max = 48000,
	.channels_min = 1,
	.channels_max = 1,
	.buffer_bytes_max = UAUD_BUF_MAX,
	.period_bytes_min = DMA_BLOCK,
	.period_bytes_max = UAUD_BUF_MAX / 2,
	.periods_min = 2,
	.periods_max = UAUD_BUF_MAX / DMA_BLOCK,
};

static void uaud_power_off(struct uaud *a)
{
	unsigned long flags;

	if (!a->powered)
		return;
	uaud_codec_off(a);
	spin_lock_irqsave(&a->lock, flags);
	uaud_dma_close(a);
	spin_unlock_irqrestore(&a->lock, flags);
	uaud_vbc_close(a);
	a->powered = false;
	a->fm = false;
}

static int uaud_pcm_open(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	struct snd_pcm_runtime *rt = ss->runtime;
	int ret;

	rt->hw = uaud_hw;
	ret = snd_pcm_hw_constraint_list(rt, 0, SNDRV_PCM_HW_PARAM_RATE,
					 &uaud_rate_list);
	if (ret < 0)
		return ret;
	/* a DMA transaction is whole VBC requests of 320 bytes (stock check) */
	ret = snd_pcm_hw_constraint_step(rt, 0, SNDRV_PCM_HW_PARAM_PERIOD_BYTES,
					 DMA_BLOCK);
	if (ret < 0)
		return ret;
	ret = snd_pcm_hw_constraint_integer(rt, SNDRV_PCM_HW_PARAM_PERIODS);
	if (ret < 0)
		return ret;
	mutex_lock(&a->pwr);
	ret = a->fm ? -EBUSY : 0;	/* the FM radio has the speaker */
	if (!ret)
		a->ss = ss;
	mutex_unlock(&a->pwr);
	return ret;
}

static int uaud_pcm_close(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);

	mutex_lock(&a->pwr);
	if (!a->fm)
		uaud_power_off(a);
	a->ss = NULL;
	mutex_unlock(&a->pwr);
	return 0;
}

/* VBC (PCM with DMA, or the FM input), codec, speaker. a->pwr held. */
static int uaud_power_on(struct uaud *a, bool fm, unsigned int rate_idx)
{
	unsigned long flags;

	uaud_power_off(a);
	uaud_vbc_open(a, fm);
	if (!fm) {
		spin_lock_irqsave(&a->lock, flags);
		uaud_dma_open(a);
		spin_unlock_irqrestore(&a->lock, flags);
	}
	a->powered = true;
	a->fm = fm;
	a->rate = uaud_rates[rate_idx];
	if (uaud_codec_on(a, uaud_rate_code[rate_idx])) {
		uaud_power_off(a);
		return -EIO;
	}
	if (fm) {
		/* nothing triggers this path: unmute the DAC now (codec ioctl 2) */
		mm_update(a->aud + AUD_DAC_CTL, 0, AUD_DAC_RAMP);
		mm_update(a->aud + AUD_DAC_CTL, AUD_DAC_MUTE, 0);
	}
	return 0;
}

static int uaud_pcm_prepare(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	struct snd_pcm_runtime *rt = ss->runtime;
	unsigned long flags;
	unsigned int i;
	int ret;

	for (i = 0; i < ARRAY_SIZE(uaud_rates); i++)
		if (uaud_rates[i] == rt->rate)
			break;
	if (i == ARRAY_SIZE(uaud_rates))
		return -EINVAL;

	spin_lock_irqsave(&a->lock, flags);
	a->buf_phys = rt->dma_addr;
	a->buf_bytes = snd_pcm_lib_buffer_bytes(ss);
	a->period_bytes = snd_pcm_lib_period_bytes(ss);
	a->pos[0] = 0;
	a->pos[1] = 0;
	spin_unlock_irqrestore(&a->lock, flags);

	mutex_lock(&a->pwr);
	ret = 0;
	if (a->fm)
		ret = -EBUSY;
	else if (!a->powered || a->rate != rt->rate)
		ret = uaud_power_on(a, false, i);
	mutex_unlock(&a->pwr);
	return ret;
}

/* stock 0x81808dd4 for each channel, then DAC unmute (codec ioctl 2) */
static void uaud_start(struct uaud *a)
{
	unsigned int ch;

	uaud_vbc_levels(a, VBC_DA_LVL);
	for (ch = 0; ch < 2; ch++) {
		uaud_dma_arm(a, ch);
		uaud_vbc_fill(a, 10);
		mm_update(a->vbc + VBC_FIFO_CTL, 0, 0x100);
		mm_update(a->vbc + VBC_FIFO_CTL, 0, 0x200);
		mm_update(a->vbc + VBC_FIFO_CTL, 0, 0x1);
		mm_update(a->vbc + VBC_FIFO_CTL, 0, 0x2);
	}
	mm_update(a->aud + AUD_DAC_CTL, 0, AUD_DAC_RAMP);
	mm_update(a->aud + AUD_DAC_CTL, AUD_DAC_MUTE, 0);
	a->running = true;
}

static void uaud_stop(struct uaud *a)
{
	a->running = false;
	uaud_dma_stop(a, 0);
	uaud_dma_stop(a, 1);
	mm_update(a->vbc + VBC_FIFO_CTL, 0x300, 0);
}

static int uaud_pcm_trigger(struct snd_pcm_substream *ss, int cmd)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	unsigned long flags;
	int ret = 0;

	spin_lock_irqsave(&a->lock, flags);
	switch (cmd) {
	case SNDRV_PCM_TRIGGER_START:
		if (a->powered)
			uaud_start(a);
		else
			ret = -EIO;
		break;
	case SNDRV_PCM_TRIGGER_STOP:
		if (a->powered)
			uaud_stop(a);
		break;
	default:
		ret = -EINVAL;
	}
	spin_unlock_irqrestore(&a->lock, flags);
	return ret;
}

static snd_pcm_uframes_t uaud_pcm_pointer(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	unsigned long flags;
	unsigned int pos;
	u32 src;

	spin_lock_irqsave(&a->lock, flags);
	pos = a->pos[0];
	if (a->running) {
		/* the channel's source address counts up as it transfers */
		src = readl_relaxed(a->dma + DMA_CHN(0) + CHN_SRC) - a->buf_phys;
		if (src >= pos && src <= pos + a->period_bytes)
			pos = src;
	}
	spin_unlock_irqrestore(&a->lock, flags);
	if (pos >= a->buf_bytes)
		pos = 0;
	return bytes_to_frames(ss->runtime, pos);
}

static const struct snd_pcm_ops uaud_pcm_ops = {
	.open = uaud_pcm_open,
	.close = uaud_pcm_close,
	.prepare = uaud_pcm_prepare,
	.trigger = uaud_pcm_trigger,
	.pointer = uaud_pcm_pointer,
};

/* --- sysfs: registers for the first phone test, speaker gain --- */

static ssize_t uaud_dump_mm(char *buf, ssize_t n, const char *name,
		       void __iomem *base, unsigned int from, unsigned int to)
{
	unsigned int off;

	for (off = from; off < to; off += 4) {
		if (!((off - from) & 0xf))
			n += sysfs_emit_at(buf, n, "%s%s %03x:", off == from ? "" : "\n",
					   name, off);
		n += sysfs_emit_at(buf, n, " %08x", readl_relaxed(base + off));
	}
	return n + sysfs_emit_at(buf, n, "\n");
}

static ssize_t uaud_dump_adi(struct uaud *a, char *buf, ssize_t n, const char *name,
			u32 from, u32 to)
{
	u32 reg;

	for (reg = from; reg < to; reg += 4) {
		if (!((reg - from) & 0xf))
			n += sysfs_emit_at(buf, n, "%s%s %03x:", reg == from ? "" : "\n",
					   name, reg & 0xfff);
		n += sysfs_emit_at(buf, n, " %04x", ums9117_adi_read(&a->adi, reg));
	}
	return n + sysfs_emit_at(buf, n, "\n");
}

static ssize_t regs_show(struct device *dev, struct device_attribute *attr,
			 char *buf)
{
	struct uaud *a = dev_get_drvdata(dev);
	ssize_t n = 0;

	n += sysfs_emit_at(buf, n,
			   "powered %d running %d rate %u irqs %lu cfg_errs %lu spurious %lu adi_timeouts %lu\n",
			   a->powered, a->running, a->rate, a->irqs, a->cfg_errs,
			   a->spurious, a->adi.timeouts);
	n = uaud_dump_adi(a, buf, n, "ana", ANA(0), ANA(0x80));
	n = uaud_dump_adi(a, buf, n, "cfga", 0x40608800u, 0x40608840u);
	n = uaud_dump_adi(a, buf, n, "glb", 0x40608c00u, 0x40608c18u);
	n = uaud_dump_mm(buf, n, "apb", a->apb, 0x00, 0x30);
	n = uaud_dump_mm(buf, n, "dma0", a->dma + DMA_CHN(0), 0x00, 0x40);
	n = uaud_dump_mm(buf, n, "dma1", a->dma + DMA_CHN(1), 0x00, 0x40);
	/* the VBC and the codec's digital part only answer with their clocks on */
	if (a->powered) {
		n = uaud_dump_mm(buf, n, "aud", a->aud, 0x00, 0x40);
		n = uaud_dump_mm(buf, n, "vbc", a->vbc, 0x00, 0x100);
	}
	return n;
}
static DEVICE_ATTR_RO(regs);

static ssize_t spk_gain_show(struct device *dev, struct device_attribute *attr,
			     char *buf)
{
	return sysfs_emit(buf, "%u\n", spk_gain & 0xf);
}

static ssize_t spk_gain_store(struct device *dev, struct device_attribute *attr,
			      const char *buf, size_t count)
{
	struct uaud *a = dev_get_drvdata(dev);
	unsigned int v;

	if (kstrtouint(buf, 0, &v) || v > 15)
		return -EINVAL;
	spk_gain = v;
	if (a->powered) {
		a->adi_err = 0;
		uaud_speaker_gain(a);
		if (a->adi_err)
			return -EIO;
	}
	return count;
}
static DEVICE_ATTR_RW(spk_gain);

/*
 * FM radio path: "0" off; "1" on at fm_rate; or a sample rate. Reading never
 * touches a register. The radio itself is tuned through /dev/wcn (wcnctl fm).
 */
static ssize_t fm_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct uaud *a = dev_get_drvdata(dev);
	ssize_t n;

	mutex_lock(&a->pwr);
	n = a->fm ? sysfs_emit(buf, "on %u\n", a->rate) : sysfs_emit(buf, "off\n");
	mutex_unlock(&a->pwr);
	return n;
}

static ssize_t fm_store(struct device *dev, struct device_attribute *attr,
			const char *buf, size_t count)
{
	struct uaud *a = dev_get_drvdata(dev);
	unsigned int v, i;
	int ret = 0;

	if (kstrtouint(buf, 0, &v))
		return -EINVAL;
	if (v == 1)
		v = fm_rate;
	for (i = 0; v && i < ARRAY_SIZE(uaud_rates); i++)
		if (uaud_rates[i] == v)
			break;
	if (v && i == ARRAY_SIZE(uaud_rates))
		return -EINVAL;

	mutex_lock(&a->pwr);
	if (!v) {
		if (a->fm)
			uaud_power_off(a);
	} else if (a->ss && a->running) {
		ret = -EBUSY;		/* a sound is playing; try again after it */
	} else if (!a->fm || a->rate != v) {
		ret = uaud_power_on(a, true, i);
		if (!ret)
			dev_info(dev, "FM path on (DAC %u Hz, speaker)\n", v);
	}
	mutex_unlock(&a->pwr);
	return ret ? ret : count;
}
static DEVICE_ATTR_RW(fm);

static struct attribute *uaud_attrs[] = {
	&dev_attr_regs.attr,
	&dev_attr_spk_gain.attr,
	&dev_attr_fm.attr,
	NULL
};
ATTRIBUTE_GROUPS(uaud);

static void __iomem *uaud_map(struct platform_device *pdev, int i)
{
	struct resource *r = platform_get_resource(pdev, IORESOURCE_MEM, i);

	/* the APB, AHB and ADI blocks are shared with the other itel drivers */
	return r ? devm_ioremap(&pdev->dev, r->start, resource_size(r)) : NULL;
}

static int uaud_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct snd_card *card;
	struct snd_pcm *pcm;
	struct uaud *a;
	unsigned int ch;
	int irq, ret;

	ret = dma_set_mask_and_coherent(dev, DMA_BIT_MASK(32));
	if (ret)
		return ret;
	ret = snd_devm_card_new(dev, SNDRV_DEFAULT_IDX1, "IT9220", THIS_MODULE,
				sizeof(*a), &card);
	if (ret)
		return ret;
	a = card->private_data;
	a->dev = dev;
	a->card = card;
	spin_lock_init(&a->lock);
	mutex_init(&a->pwr);
	a->vbc = uaud_map(pdev, 0);
	a->aud = uaud_map(pdev, 1);
	a->apb = uaud_map(pdev, 2);
	a->dma = uaud_map(pdev, 3);
	a->ahb = uaud_map(pdev, 4);
	a->adi.base = uaud_map(pdev, 5);
	if (!a->vbc || !a->aud || !a->apb || !a->dma || !a->ahb || !a->adi.base)
		return -ENOMEM;
	platform_set_drvdata(pdev, a);

	irq = platform_get_irq(pdev, 0);
	if (irq < 0)
		return irq;
	/*
	 * Stock is gone: no channel of the AP DMA may raise the interrupt
	 * until this driver arms one.
	 */
	writel_relaxed(AHB_EB_DMA, a->ahb + AHB_EB_SET);
	for (ch = 0; ch < DMA_CHANNELS; ch++) {
		writel_relaxed(0, a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
	}
	uaud_dma_close(a);
	ret = devm_request_irq(dev, irq, uaud_irq, 0, "ums9117-audio", a);
	if (ret)
		return ret;

	ret = snd_pcm_new(card, "IT9220 speaker", 0, 1, 0, &pcm);
	if (ret)
		return ret;
	pcm->private_data = a;
	strscpy(pcm->name, "IT9220 speaker");
	snd_pcm_set_ops(pcm, SNDRV_PCM_STREAM_PLAYBACK, &uaud_pcm_ops);
	snd_pcm_set_managed_buffer_all(pcm, SNDRV_DMA_TYPE_DEV, dev,
				       UAUD_BUF_MAX, UAUD_BUF_MAX);
	strscpy(card->driver, "ums9117-audio");
	strscpy(card->shortname, "IT9220");
	strscpy(card->longname, "itel IT9220 loudspeaker (UMS9117 VBC, SC2720 codec)");
	ret = snd_card_register(card);
	if (ret)
		return ret;
	dev_info(dev, "speaker PCM ready (gain %u, PA fields %s)\n", spk_gain & 0xf,
		 pa_cfg < 0 ? "as found" : "from pa_cfg");
	return 0;
}

static const struct of_device_id uaud_of_match[] = {
	{ .compatible = "itel,ums9117-audio" },
	{ }
};
MODULE_DEVICE_TABLE(of, uaud_of_match);

static struct platform_driver uaud_driver = {
	.probe = uaud_probe,
	.driver = {
		.name = "ums9117-audio",
		.of_match_table = uaud_of_match,
		.dev_groups = uaud_groups,
	},
};
module_platform_driver(uaud_driver);

MODULE_DESCRIPTION("itel IT9220 (UMS9117) loudspeaker: VBC, SC2720 codec, AP DMA");
MODULE_LICENSE("GPL");
