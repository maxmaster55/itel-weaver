// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117): loudspeaker playback as an ALSA PCM.
 *
 *   card "IT9220", pcmC0D0p: S16_LE, mono, 8000..48000 Hz
 *
 * The sound path is the stock one (docs/linux.md):
 *
 *   PCM buffer -> AP DMA (two channels, requests 30 and 29)
 *     -> VBC DA FIFOs 0x40021004 / 0x40021000
 *     -> codec digital part at 0x40000000 (sample rate, DAC enable, mute)
 *     -> SC2720 codec analog part over ADI (DAC, "lout" driver, speaker PA)
 *
 * Every register write below is one the stock KernelImg makes when it plays
 * PCM on the loudspeaker; src/re/audio_trace_emu.py prints that sequence
 * with the stock code addresses, and the comments name them. What is NOT
 * taken from stock is listed in docs/linux.md: both DMA channels read the same
 * mono buffer (stock keeps one buffer per channel), a period is re-armed
 * from the interrupt handler, and the speaker gain default.
 *
 * FM radio (docs/linux.md): the Marlin2 chip sends the radio's audio digitally to
 * the VBC, which feeds the same DAC and speaker path straight from that
 * input, with no DMA. Stock's ARMVB_FM_Play (UserImg 0x8868270e) opens the
 * audio device with flags 0xC0000080 instead of the PCM's 0xC0001000; the
 * DAI table sends bit 2 of that to the VBC set-up 0x81809914. Writing a
 * sample rate (or 1) to the sysfs file "fm" sets that path up with the
 * speaker on, "0" turns it off. While it is on the playback PCM cannot be
 * opened; the capture PCM can, and then records the radio itself: stock's
 * ARMVB_FMAd_Play (UserImg 0x88682f10) opens the AD side with 0x30000080
 * and no codec input, so the AD FIFOs carry the FM input (docs/linux.md).
 *
 * Output route (sysfs "route": speaker or headphone) for the PCM and FM:
 * the headphone part is the stock route 4 sequence (audio_trace_emu.py hp):
 * "__sprd_codec_ap_hp 1" (0x817830ac), then the depop start 0x8178286a with
 * its DC calibration and output capacitor charge, polled as stock polls
 * them. Who decides the route is user space (it reads the headset jack from
 * the PMIC driver).
 *
 * Microphone (pcmC0D0c, S16_LE mono, 8000..48000 Hz in 4000 Hz steps), the
 * stock record sequence (flags 0x30001000, docs/linux.md "Microphone"): the ADC
 * and the main microphone bias in the SC2720, ADC rate and enables in the
 * codec digital part, the VBC's two AD FIFOs 0x40021014 / 0x40021010 read by
 * AP DMA channels 2 and 3 (requests 32 and 31). Both run, as in stock; the
 * side in mic_side goes to the PCM, the other to a scratch buffer, and the
 * sysfs file "mic" shows the level of both. Capture and playback share the
 * VBC and the codec's common part (full duplex); the FM path excludes
 * capture. Capture is refused while another owner (stock's audio stack in
 * mocord, in a call) has the microphone or the VBC, and every ADI register
 * the capture path changes is put back when it stops.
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

/*
 * ADC PGA gain code 0..7 (ANA_CDC1 11:9 left, 8:6 right; stock 0x81782280).
 * Stock takes it from the calibration data (codec ioctl, level & 7); the
 * phone's value and which end is loud are not known. sysfs "mic_gain".
 */
static unsigned int mic_gain = 4;
module_param(mic_gain, uint, 0644);
MODULE_PARM_DESC(mic_gain, "Microphone PGA gain code 0..7");

/*
 * Which AD channel the capture PCM gets: 0 = AD0 (FIFO 0x40021014, request
 * 32, the stock "left"), 1 = AD1. Stock records both; which one carries the
 * main microphone is not proven (sysfs "mic" shows both levels).
 */
static unsigned int mic_side;
module_param(mic_side, uint, 0644);
MODULE_PARM_DESC(mic_side, "AD channel for the capture PCM: 0 = AD0/left, 1 = AD1/right");

/*
 * Headphone gain fields (ANA_CDC4 7:4 left, 3:0 right). Stock takes them
 * from the calibration data; 15 is what it writes when it mutes them, so 15
 * is taken as quiet. 8 is a cautious middle for ears (not proven).
 */
static unsigned int hp_gain = 8;
module_param(hp_gain, uint, 0644);
MODULE_PARM_DESC(hp_gain, "Headphone gain code 0..15 (ANA_CDC4 7:0; 15 = stock mute value)");

/* Refuse playback/FM/capture while someone else has the microphone or VBC. */
static bool call_check = true;
module_param(call_check, bool, 0644);
MODULE_PARM_DESC(call_check, "Refuse audio ops while another owner (a call) uses the mic or VBC");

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
#define VBC_AD1_FIFO		0x1010
#define VBC_AD0_FIFO		0x1014
#define VBC_FIFO_AD_ON		0x0030u	/* AD0, AD1 FIFO on (0x81813074) */
#define VBC_FIFO_AD_DMA		0x3000u	/* AD0, AD1 DMA requests (0x818131b6) */
#define VBC_LVL_FULL		160u
#define VBC_LVL_EMPTY		80u

/* codec digital part (0x40000000) */
#define AUD_TOP			0x00	/* bit 0, 2: DAC left, right on */
#define AUD_08			0x08
#define AUD_DAC_CTL		0x0c	/* 3:0 rate, 9:4 = 11, 14 mute, 15 ramp */
#define AUD_10			0x10
#define AUD_14			0x14
#define AUD_ADC_CTL		0x18	/* 3:0 ADC rate = rate / 4000 (0x8184f0f6) */
#define AUD_TOP_ADC		0x000au	/* AUD_TOP bits 1, 3: ADC left, right on */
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
#define ANA_CLK0		ANA(0x18)	/* 0x800: ADC clock */
#define ANA_CDC0		ANA(0x1c)	/* ADC: 0xf0a0 on, 0x40/0x10 resets */
#define ANA_CDC0_ADC		0xf0a0u
#define ANA_CDC1		ANA(0x20)	/* 11:9, 8:6: ADC PGA gain */
#define ANA_CDC2		ANA(0x24)	/* 0x2001: speaker "lout" driver */
#define ANA_CDC3		ANA(0x28)	/* 0x40: DAC to speaker switch */
#define ANA_CDC4		ANA(0x2c)	/* gains: speaker, earpiece, HP L, HP R */
#define ANA_3C			ANA(0x3c)
#define ANA_DCL_4C		ANA(0x4c)	/* headphone DC calibration set-up */
#define ANA_DCL_54		ANA(0x54)
#define ANA_DCL_58		ANA(0x58)
#define ANA_DCL_5C		ANA(0x5c)	/* bit 0: fast charge pulse */
#define ANA_STS2		ANA(0x64)	/* depop control and status */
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
/* capture (0x818136dc trace): source (the AD FIFO) fixed, destination +2 */
#define CHN_FRG_VBC_AD		0x51100000u
#define CHN_STEP_AD		0x00020000u
#define DMA_BLOCK		320u		/* bytes per VBC request (stock) */
#define DMA_REQ_DA0		30
#define DMA_REQ_DA1		29
#define DMA_REQ_AD0		32
#define DMA_REQ_AD1		31
#define DMA_CH_AD		2		/* AD0 on channel 2, AD1 on 3 */

#define UAUD_BUF_MAX		(64 * 1024)

/*
 * ADI registers the codec paths write, saved before capture powers the
 * codec: the codec's own registers whole, the shared PMIC ones only in
 * their audio bits (interface clocks, module enable last).
 */
static const struct {
	u32 reg, mask;
} uaud_snap_regs[] = {
	{ ANA(0x00), 0xffff }, { ANA(0x04), 0xffff }, { ANA(0x08), 0xffff },
	{ ANA(0x0c), 0xffff }, { ANA(0x10), 0xffff }, { ANA(0x14), 0xffff },
	{ ANA(0x18), 0xffff }, { ANA(0x1c), 0xffff }, { ANA(0x20), 0xffff },
	{ ANA(0x24), 0xffff }, { ANA(0x28), 0xffff }, { ANA(0x2c), 0xffff },
	{ ANA(0x3c), 0xffff }, { ANA(0x7c), 0xffff },
	{ 0x40608830u, 0xffff }, { 0x40608838u, 0xffff },
	{ 0x40608c0cu, 0x0003 },
	{ 0x40608c08u, 0x0010 },
};

/* fields the microphone part changes, put back when it stops */
static const struct {
	u32 reg, mask;
} uaud_ad_fields[] = {
	{ ANA(0x00), 0x0404 }, { ANA(0x04), 0x0007 }, { ANA(0x08), 0x01e0 },
	{ ANA(0x18), 0x0800 }, { ANA(0x1c), 0xf0f0 }, { ANA(0x20), 0x0fc0 },
	{ ANA(0x28), 0x0008 }, { 0x40608830u, 0x0028 },
};

struct uaud {
	struct device *dev;
	void __iomem *vbc, *aud, *apb, *dma, *ahb;
	struct ums9117_adi adi;
	int irq;
	int adi_err;			/* first ADI error of a sequence */
	spinlock_t lock;		/* DMA state, against the interrupt */
	struct snd_card *card;
	struct snd_pcm_substream *ss;	/* playback */
	struct snd_pcm_substream *cs;	/* capture */
	struct mutex pwr;		/* powered, fm, da, ad, rates: PCM ops and sysfs */
	bool fm;			/* powered for the FM radio, not the PCM */
	bool powered;			/* VBC and the codec's common part are set up */
	bool da;			/* DAC and speaker on (PCM or FM) */
	bool ad;			/* AD side on: microphone, or the FM input (ad_fm) */
	bool ad_fm;			/* capture records the FM input, no codec input */
	bool hp;			/* route: headphone (else speaker) */
	bool out_hp;			/* the output that is on now is the headphone */
	unsigned int hp_cal_ms;		/* last DC calibration time, 0 = timed out */
	bool running;			/* playback DMA */
	bool crunning;			/* capture DMA */
	u32 buf_phys;
	unsigned int buf_bytes, period_bytes;
	unsigned int pos[2];		/* start of each channel's period */
	unsigned int rate;
	/* capture: the PCM buffer gets AD channel cside, the scratch the other */
	u32 cbuf_phys;
	void *cbuf_area;		/* protected by a->pwr against hw_free */
	unsigned int cbuf_bytes, cperiod_bytes, cside;
	unsigned int cpos[2];
	void *scratch;
	dma_addr_t scratch_phys;
	unsigned int ad_rate;
	unsigned long irqs, cfg_errs, spurious, cirqs;
	/* ADI values from before capture powered the codec, and the AD fields */
	u32 snap[ARRAY_SIZE(uaud_snap_regs)];
	bool snap_valid;
	u32 ad_saved[ARRAY_SIZE(uaud_ad_fields)];
	bool ad_saved_ok;
};

/*
 * DMA channel 0 feeds DA0 (0x40021004), channel 1 feeds DA1; channel 2
 * reads AD0 (0x40021014), channel 3 AD1 (0x40021010), as in stock.
 */
static const struct {
	unsigned int req, fifo;
} uaud_chn[4] = {
	{ DMA_REQ_DA0, VBC_DA0_FIFO },
	{ DMA_REQ_DA1, VBC_DA1_FIFO },
	{ DMA_REQ_AD0, VBC_AD0_FIFO },
	{ DMA_REQ_AD1, VBC_AD1_FIFO },
};

/* capture rates: the ADC runs at 4000 Hz * code (0x8184f0f6) */
static const unsigned int uaud_ad_rates[] = {
	8000, 12000, 16000, 24000, 32000, 48000,
};

static const struct snd_pcm_hw_constraint_list uaud_ad_rate_list = {
	.count = ARRAY_SIZE(uaud_ad_rates),
	.list = uaud_ad_rates,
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
	mm_update(v + VBC_FIFO_CTL, 0x3333, 0);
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

/*
 * Take the values of every ADI register the codec paths write, after the
 * audio module is on (its registers answer then) and before the reset.
 */
static void uaud_snapshot(struct uaud *a)
{
	unsigned int i;

	a->snap_valid = false;
	for (i = 0; i < ARRAY_SIZE(uaud_snap_regs); i++)
		if (ums9117_adi_read_checked(&a->adi, uaud_snap_regs[i].reg, &a->snap[i]))
			return;
	a->snap_valid = true;
}

/* Write back what uaud_snapshot() saw, where it differs; module enable last. */
static void uaud_restore(struct uaud *a)
{
	unsigned int i;
	u32 v, m;

	if (!a->snap_valid)
		return;
	a->snap_valid = false;
	for (i = 0; i < ARRAY_SIZE(uaud_snap_regs); i++) {
		m = uaud_snap_regs[i].mask;
		if (ums9117_adi_read_checked(&a->adi, uaud_snap_regs[i].reg, &v) ||
		    !((v ^ a->snap[i]) & m))
			continue;
		if (ums9117_adi_update(&a->adi, uaud_snap_regs[i].reg, m, a->snap[i] & m))
			dev_err(a->dev, "restore ADI %#x failed\n", uaud_snap_regs[i].reg);
	}
}

/*
 * The part playback and capture share: module on, codec reset, the digital
 * part's set-up, the analog part on, every output off, interface clocks.
 * @dac_code is the DAC rate code (0 when capture powers the codec, as stock).
 */
static int uaud_codec_common_on(struct uaud *a, unsigned int dac_code, bool snap)
{
	void __iomem *d = a->aud;
	u32 module = 0;

	a->adi_err = 0;

	/* state 1 (0x81813ed0): module on, reset the codec */
	if (snap && ums9117_adi_read_checked(&a->adi, PMIC_MODULE_EN, &module))
		return -EIO;
	aupd(a, PMIC_MODULE_EN, 0, 0x10);
	if (snap && !a->adi_err) {
		uaud_snapshot(a);
		/* the module bit as it was before this driver set it */
		a->snap[ARRAY_SIZE(uaud_snap_regs) - 1] = module;
	}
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
	mm_update(d + AUD_DAC_CTL, 0xf, dac_code);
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

	/* state 9 (0x81815136) and state 5 (0x8181439e): interface clocks */
	aupd(a, PMIC_CLK_EN, 0, 0x3);
	return a->adi_err;
}

static int uaud_spk_on(struct uaud *a);
static int uaud_hp_on(struct uaud *a);

/* DAC and the routed output (playback and FM), after the common part. */
static int uaud_codec_da_on(struct uaud *a, unsigned int rate_code)
{
	void __iomem *d = a->aud;

	a->adi_err = 0;

	/* state 9 (0x81815136): DAC on */
	mm_update(d + AUD_DAC_CTL, 0xf, rate_code);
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

	/*
	 * state 3 (0x812c33a4): gain; microphone bias off (0x8178250c) unless
	 * the microphone is recording (stock keeps an open input's mic on)
	 */
	if (!a->ad || a->ad_fm) {
		aupd(a, ANA_PMU1, 0x7, 0x2);
		aupd(a, ANA_PMU0, 0, 0x0004);
		aupd(a, ANA_PMU0, 0x0400, 0);
	}
	if (a->adi_err)
		return a->adi_err;
	return a->hp ? uaud_hp_on(a) : uaud_spk_on(a);
}

static int uaud_spk_on(struct uaud *a)
{
	a->out_hp = false;
	uaud_speaker_gain(a);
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

static void uaud_hp_gain(struct uaud *a)
{
	u32 g = hp_gain & 0xf;

	aupd(a, ANA_CDC4, 0x00ff, g << 4 | g);
}

/* poll ANA_STS2 until all of @bits are set; false on timeout or ADI error */
static bool uaud_sts2_wait(struct uaud *a, u32 bits, unsigned int tries,
			   unsigned int ms, bool twice)
{
	u32 v;

	while (tries--) {
		if (ums9117_adi_read_checked(&a->adi, ANA_STS2, &v))
			return false;
		if ((v & bits) == bits) {
			if (!twice)
				return true;
			usleep_range(5000, 6000);
			if (!ums9117_adi_read_checked(&a->adi, ANA_STS2, &v) &&
			    (v & bits) == bits)
				return true;
		}
		msleep(ms);
	}
	return false;
}

/*
 * Headphone: the stock route 4 sequence (audio_trace_emu.py hp, state 11
 * then state 3). "__sprd_codec_ap_hp 1" (0x817830ac), then the depop start
 * 0x8178286a: outputs off, the fast charge (0x817827dc, 65 ms), the DC
 * calibration (wait for ANA_STS2 bits 12 and 10, 20 x 15 ms as stock) and
 * the output capacitor charge (0x817829f8: bits 5 and 4, 30 x 20 ms), then
 * the output registers back as they were.
 */
static int uaud_hp_on(struct uaud *a)
{
	ktime_t t0;
	u32 cdc2 = 0, cdc3 = 0;

	a->out_hp = true;
	aupd(a, ANA_CDC4, 0, 0xf000);			/* speaker muted */
	uaud_hp_gain(a);
	if (a->adi_err)
		return a->adi_err;
	msleep(80);					/* 0x817830ee */
	aupd(a, ANA_CDC2, 0, 0x0010);
	aupd(a, ANA_CDC2, 0, 0x0008);
	aupd(a, ANA_CDC2, 0, 0x0004);
	aupd(a, ANA_CDC2, 0, 0x0400);
	aupd(a, ANA_CDC2, 0, 0x0100);
	usleep_range(1000, 1500);
	aupd(a, ANA_CDC2, 0x0400, 0);
	aupd(a, ANA_CDC2, 0x0100, 0);
	aupd(a, ANA_CDC2, 0, 0x0200);
	aupd(a, ANA_CDC2, 0, 0x0080);
	aupd(a, ANA_CDC2, 0, 0x1000);
	aupd(a, ANA_CDC2, 0, 0x0800);			/* 0x81814822 */
	aupd(a, ANA_CDC3, 0, 0x0200);			/* 0x817824b6 */
	aupd(a, ANA_CDC3, 0, 0x0100);
	if (a->adi_err)
		return a->adi_err;

	/* "__sprd_codec_ap_hp_depop_en 1" (0x817832c4): the ap_en pulses */
	apulse(a, ANA_CLK0, 0x400);
	apulse(a, ANA_3C, 0x20);
	apulse(a, ANA_3C, 0x01);

	/* depop start 0x8178286a: keep the outputs, switch them off */
	if (ums9117_adi_read_checked(&a->adi, ANA_CDC2, &cdc2) ||
	    ums9117_adi_read_checked(&a->adi, ANA_CDC3, &cdc3))
		return -EIO;
	t0 = ktime_get();
	aupd(a, ANA_CDC2, 0xffff, 0);
	aupd(a, ANA_CDC3, 0x1000, 0);
	aupd(a, ANA_CDC3, 0x0200, 0);
	aupd(a, ANA_CDC3, 0x0100, 0);
	aupd(a, ANA_CDC3, 0x0080, 0);
	aupd(a, ANA_STS2, 0xffff, 0);
	/* fast charge 0x817827dc */
	aupd(a, ANA_CDC2, 0x2000, 0);
	aupd(a, ANA_CDC2, 0x0001, 0);
	aupd(a, ANA_STS2, 0, 0x2000);
	aupd(a, ANA_DCL_5C, 0, 0x0001);
	usleep_range(1000, 1500);
	aupd(a, ANA_DCL_5C, 0x0001, 0);
	msleep(65);
	msleep(5);
	/* DC calibration */
	aupd(a, ANA_CDC2, 0, 0x0004);			/* 0x8178242c(1) */
	aupd(a, ANA_STS2, 0, 0x2000);
	aupd(a, ANA_STS2, 0, 0x4000);
	aupd(a, ANA_DCL_4C, 0xffff, 0xffff);
	aupd(a, ANA_DCL_54, 0xffff, 0x4cd8);
	aupd(a, ANA_DCL_58, 0xffff, 0x2e6c);
	aupd(a, ANA_DCL_5C, 0xffff, 0xa820);
	if (a->adi_err)
		return a->adi_err;
	usleep_range(2000, 2500);
	aupd(a, ANA_STS2, 0x8000, 0);
	aupd(a, ANA_STS2, 0, 0x8000);
	aupd(a, ANA_STS2, 0xffff, 0xe000);
	if (a->adi_err)
		return a->adi_err;
	a->hp_cal_ms = 0;
	if (uaud_sts2_wait(a, BIT(12) | BIT(10), 20, 15, true))
		a->hp_cal_ms = max_t(unsigned int, 1, ktime_ms_delta(ktime_get(), t0));
	else
		dev_warn(a->dev, "headphone DC calibration timed out\n");
	aupd(a, ANA_CDC2, 0xffff, 0);			/* 0x817829e4 */
	/* output capacitor charge 0x817829f8 */
	if (uaud_sts2_wait(a, BIT(10), 20, 5, false)) {
		aupd(a, ANA_STS2, 0, 0x0100);
		aupd(a, ANA_STS2, 0, 0x0080);
		aupd(a, ANA_STS2, 0, 0x0040);
		usleep_range(2000, 2500);
		aupd(a, ANA_STS2, 0, 0x0200);
		if (!uaud_sts2_wait(a, BIT(5) | BIT(4), 30, 20, false))
			dev_warn(a->dev, "headphone capacitor charge timed out\n");
	}
	/* 0x81782b4e: the outputs back */
	aupd(a, ANA_CDC2, 0xffff, cdc2);
	aupd(a, ANA_CDC3, 0xffff, cdc3);
	dev_info(a->dev, "headphone on (DC calibration %u ms, depop %lld ms)\n",
		 a->hp_cal_ms, ktime_ms_delta(ktime_get(), t0));
	return a->adi_err;
}

/* close of route 4 (trace "hp close"): "__sprd_codec_ap_hp 0" */
static void uaud_hp_off(struct uaud *a)
{
	aupd(a, ANA_CDC3, 0x0200, 0);
	aupd(a, ANA_CDC3, 0x0100, 0);
	aupd(a, ANA_CDC4, 0, 0x00ff);
	aupd(a, ANA_CDC2, 0x0200, 0);
	aupd(a, ANA_CDC2, 0x0080, 0);
	aupd(a, ANA_CDC2, 0x0010, 0);
	aupd(a, ANA_CDC2, 0x0008, 0);
	aupd(a, ANA_CDC2, 0x0004, 0);
	aupd(a, ANA_CDC2, 0x1000, 0);
	aupd(a, ANA_CDC2, 0x0800, 0);
}

static void uaud_spk_off(struct uaud *a)
{
	aupd(a, ANA_CDC3, 0x0040, 0);
	usleep_range(10000, 12000);
	aupd(a, ANA_CDC4, 0, 0xf000);
	aupd(a, ANA_CDC2, 0x2000, 0);
	aupd(a, ANA_CDC2, 0x0001, 0);
}

/* Output and DAC off, as stock closes the output (states 12, 13, 9). */
static void uaud_codec_da_off(struct uaud *a)
{
	void __iomem *d = a->aud;

	a->adi_err = 0;
	if (a->out_hp)
		uaud_hp_off(a);
	else
		uaud_spk_off(a);

	/* DAC mute with its ramp; stock waits for interrupt 20, 600 ms at most */
	mm_update(d + AUD_DAC_CTL, 0, AUD_DAC_RAMP);
	mm_update(d + AUD_DAC_CTL, 0, AUD_DAC_MUTE);
	msleep(30);
	mm_update(d + AUD_TOP, 0x1, 0);
	mm_update(d + AUD_TOP, 0x4, 0);
	/* ap_en set these too: kept while the ADC runs (not traced in stock) */
	if (!a->ad || a->ad_fm) {
		aupd(a, ANA_CLK0, 0x200, 0);
		aupd(a, ANA_CLK0, 0x100, 0);
	}
	aupd(a, ANA_CDC3, 0x1000, 0);
	aupd(a, CFGA_30, 0x04, 0);
	aupd(a, CFGA_30, 0x10, 0);
}

/* Interface clocks off, then "__sprd_codec2720_ap_en 0" (state 1). */
static void uaud_codec_common_off(struct uaud *a)
{
	a->adi_err = 0;
	aupd(a, PMIC_CLK_EN, 0x3, 0);
	aupd(a, ANA_CLK0, 0x4000, 0);
	aupd(a, ANA_CLK0, 0x1000, 0);
	apulse(a, ANA_CLK0, 0x400);
	aupd(a, ANA_CLK0, 0x0800, 0);
	aupd(a, ANA_CLK0, 0x0200, 0);
	aupd(a, ANA_CLK0, 0x0100, 0);
	aupd(a, ANA_3C, 0x40, 0);
	aupd(a, CFGA_38, 0x10, 0);
	aupd(a, CFGA_38, 0x02, 0);
	aupd(a, CFGA_38, 0x01, 0);
	aupd(a, ANA_PMU0, 0x1000, 0);
	aupd(a, ANA_PMU0, 0x0800, 0);
	aupd(a, ANA_PMU0, 0x2000, 0);
	writel_relaxed(APB_EB_AUD, a->apb + APB_CLR + APB_EB);
}

/* ADC reset pulses of "__sprd_codec_ap_adc" (0x817821ea): 1 ms each */
static void uaud_adc_resets(struct uaud *a)
{
	aupd(a, ANA_CDC0, 0, 0x40);
	usleep_range(1000, 1500);
	aupd(a, ANA_CDC0, 0x40, 0);
	aupd(a, ANA_CDC0, 0, 0x10);
	usleep_range(1000, 1500);
	aupd(a, ANA_CDC0, 0x10, 0);
}

static void uaud_mic_gain(struct uaud *a)
{
	u32 g = mic_gain & 7;

	aupd(a, ANA_CDC1, 0x0fc0, g << 9 | g << 6);	/* 0x81782280 */
}

/*
 * ADC and main microphone, after the common part: the stock record trace
 * (audio_trace_emu.py rec): states 5, 6 and 3, then codec ioctl 4.
 */
static int uaud_codec_ad_on(struct uaud *a, unsigned int ad_code)
{
	void __iomem *d = a->aud;
	unsigned int i;

	a->adi_err = 0;
	a->ad_saved_ok = false;
	for (i = 0; i < ARRAY_SIZE(uaud_ad_fields); i++)
		if (ums9117_adi_read_checked(&a->adi, uaud_ad_fields[i].reg, &a->ad_saved[i]))
			return -EIO;
	a->ad_saved_ok = true;

	/* state 5 (0x8181439e): "__sprd_codec_ap_adc 1" (0x81783230) */
	aupd(a, ANA_CDC0, 0, 0x8000);
	aupd(a, ANA_CDC0, 0, 0x4000);
	aupd(a, ANA_CDC0, 0, 0x2000);		/* left */
	aupd(a, ANA_CDC0, 0, 0x1000);		/* right */
	aupd(a, ANA_CDC0, 0, 0x0080);		/* left */
	aupd(a, ANA_CDC0, 0, 0x0020);		/* right */
	uaud_adc_resets(a);
	aupd(a, ANA_CLK0, 0, 0x0800);		/* 0x817820f0 */
	aupd(a, CFGA_30, 0, 0x08);		/* 0x817826f8 */
	aupd(a, CFGA_30, 0, 0x20);
	if (a->adi_err)
		return a->adi_err;

	/* state 6 (0x8181442c): ADC left and right on in the digital part */
	mm_update(d + AUD_TOP, 0, 0x2);
	mm_update(d + AUD_TOP, 0, 0x8);
	uaud_adc_resets(a);

	/* state 3: ADC rate (0x8184f122), PGA gain (0x812c2b24) */
	mm_update(d + AUD_ADC_CTL, 0xf, ad_code);
	uaud_mic_gain(a);

	/* codec ioctl 4: "__sprd_codec_ap_main_mic 1" (0x8178250c) */
	aupd(a, ANA_PMU1, 0x7, 0x2);		/* 0x81781fd8(2) */
	aupd(a, ANA_PMU0, 0x0004, 0);		/* 0x81781fd0(0) */
	aupd(a, ANA_PMU0, 0, 0x0400);		/* 0x81781f92(1): bias on */
	aupd(a, ANA_PMU2, 0x01e0, 0x01e0);	/* 0x81781ffc(15) */
	aupd(a, ANA_CDC3, 0, 0x0008);		/* 0x817824e4(1): main mic */
	return a->adi_err;
}

/* The stock close order (trace "rec close"), then the saved fields back. */
static void uaud_codec_ad_off(struct uaud *a)
{
	unsigned int i;

	a->adi_err = 0;
	/* "__sprd_codec_ap_main_mic 0" */
	aupd(a, ANA_PMU1, 0x7, 0x2);
	aupd(a, ANA_PMU0, 0, 0x0004);
	aupd(a, ANA_PMU0, 0x0400, 0);
	aupd(a, ANA_CDC3, 0x0008, 0);
	/* "__sprd_codec_ap_adc 0" */
	aupd(a, ANA_CDC0, 0x8000, 0);
	aupd(a, ANA_CDC0, 0x4000, 0);
	aupd(a, ANA_CDC0, 0x2000, 0);
	aupd(a, ANA_CDC0, 0x1000, 0);
	aupd(a, ANA_CDC0, 0x0080, 0);
	aupd(a, ANA_CDC0, 0x0020, 0);
	uaud_adc_resets(a);
	aupd(a, ANA_CLK0, 0x0800, 0);
	aupd(a, CFGA_30, 0x08, 0);
	aupd(a, CFGA_30, 0x20, 0);
	mm_update(a->aud + AUD_TOP, AUD_TOP_ADC, 0);
	for (i = 0; a->ad_saved_ok && i < ARRAY_SIZE(uaud_ad_fields); i++)
		aupd(a, uaud_ad_fields[i].reg, uaud_ad_fields[i].mask,
		     a->ad_saved[i] & uaud_ad_fields[i].mask);
}

/* --- DMA (stock dma_phy.c 0x812a9698.., VBC use 0x81808dd4, 0x81813694) --- */

static void uaud_dma_int_clear(struct uaud *a, unsigned int ch)
{
	mm_update(a->dma + DMA_CHN(ch) + CHN_INTC, 0, CHN_INT_CLR);
}

/*
 * One period: channels 0, 1 from @pos of the PCM buffer to their DA FIFO;
 * channels 2, 3 from their AD FIFO to the capture buffer (the PCM's for
 * the side in cside, else the scratch buffer). Lock held.
 */
static void uaud_dma_arm(struct uaud *a, unsigned int ch)
{
	void __iomem *c = a->dma + DMA_CHN(ch);
	u32 fifo = 0x40020000u + uaud_chn[ch].fifo;
	bool cap = ch >= DMA_CH_AD;
	unsigned int side = ch - DMA_CH_AD;
	u32 mem, len;

	if (cap) {
		mem = (side == a->cside ? a->cbuf_phys : a->scratch_phys) + a->cpos[side];
		len = a->cperiod_bytes;
	} else {
		mem = a->buf_phys + a->pos[ch];
		len = a->period_bytes;
	}
	writel_relaxed(0, c + CHN_CFG);
	writel_relaxed(CHN_CFG_PRIO3, c + CHN_CFG);
	writel_relaxed(cap ? fifo : mem, c + CHN_SRC);
	writel_relaxed(cap ? mem : fifo, c + CHN_DES);
	writel_relaxed((cap ? CHN_FRG_VBC_AD : CHN_FRG_VBC) | DMA_BLOCK, c + CHN_FRG_LEN);
	writel_relaxed(DMA_BLOCK, c + CHN_BLK_LEN);
	writel_relaxed(len, c + CHN_TRSC_LEN);
	/* playback: source +2, FIFO fixed; capture: FIFO fixed, destination +2 */
	writel_relaxed(cap ? CHN_STEP_AD : 2, c + CHN_TRSF_STEP);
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

/*
 * stock _VBC_DMA_Open 0x81809592: clock, request routing, interrupts for
 * channels @first and @first + 1 (0: playback, DMA_CH_AD: capture)
 */
static void uaud_dma_open(struct uaud *a, unsigned int first)
{
	unsigned int ch, req;

	writel_relaxed(AHB_EB_DMA, a->ahb + AHB_EB_SET);
	for (ch = first; ch < first + 2; ch++) {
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

static void uaud_dma_close(struct uaud *a, unsigned int first)
{
	unsigned int ch;

	for (ch = first; ch < first + 2; ch++) {
		uaud_dma_stop(a, ch);
		writel_relaxed(0, a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
		writel_relaxed(0, a->dma + DMA_REQ_CID(uaud_chn[ch].req));
	}
}

static irqreturn_t uaud_irq(int irq, void *data)
{
	struct uaud *a = data;
	struct snd_pcm_substream *ss = NULL, *cs = NULL;
	u32 pending = readl_relaxed(a->dma + DMA_INT_MSK_STS) & 0xf;
	bool elapsed = false, celapsed = false;
	unsigned int ch;

	if (!pending)
		return IRQ_NONE;
	spin_lock(&a->lock);
	a->irqs++;
	for (ch = 0; ch < 4; ch++) {
		u32 st;

		if (!(pending & BIT(ch)))
			continue;
		st = readl_relaxed(a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
		if (st & CHN_INT_CFGERR)
			a->cfg_errs++;
		if (!(st & CHN_INT_TRSC))
			continue;
		if (ch >= DMA_CH_AD) {
			unsigned int side = ch - DMA_CH_AD;

			if (!a->crunning) {
				a->spurious++;
				continue;
			}
			a->cpos[side] += a->cperiod_bytes;
			if (a->cpos[side] >= a->cbuf_bytes)
				a->cpos[side] = 0;
			uaud_dma_arm(a, ch);
			if (side == a->cside) {
				a->cirqs++;
				celapsed = true;
			}
			continue;
		}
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
	if (elapsed)
		ss = a->ss;
	if (celapsed)
		cs = a->cs;
	spin_unlock(&a->lock);
	if (ss)
		snd_pcm_period_elapsed(ss);
	if (cs)
		snd_pcm_period_elapsed(cs);
	return IRQ_HANDLED;
}

/* --- power: a->pwr held --- */

/*
 * Someone else has the microphone or the VBC: stock's audio stack (mocord
 * with T_AUDIO) during a call. The VBC owner bits (APB +0x20 19:18, stock
 * 0x81812e50: cleared = the AP drives it) or the ADC or the main microphone
 * switched on while this driver's microphone part is off.
 */
static const char *uaud_foreign(struct uaud *a)
{
	u32 v;

	if (!call_check)
		return NULL;
	if (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)
		return "the VBC is handed over";
	/* Our own active microphone owns the ADC and main-mic bias (full duplex). */
	if (a->ad && !a->ad_fm)
		return NULL;
	if (ums9117_adi_read_checked(&a->adi, PMIC_MODULE_EN, &v))
		return "ADI read failed";
	if (!(v & 0x10))
		return NULL;			/* audio module off: nobody uses it */
	if (ums9117_adi_read_checked(&a->adi, ANA_CDC0, &v))
		return "ADI read failed";
	if (v & ANA_CDC0_ADC)
		return "the ADC is on";
	if (ums9117_adi_read_checked(&a->adi, ANA_CDC3, &v))
		return "ADI read failed";
	if (v & 0x8)
		return "the main microphone is on";
	return NULL;
}

/* VBC and the codec's common part; @snap: save the ADI state first */
static int uaud_common_on(struct uaud *a, bool fm, unsigned int dac_code, bool snap)
{
	uaud_vbc_open(a, fm);
	a->powered = true;
	a->fm = fm;
	return uaud_codec_common_on(a, dac_code, snap) ? -EIO : 0;
}

static void uaud_common_off(struct uaud *a)
{
	unsigned long flags;

	uaud_codec_common_off(a);
	spin_lock_irqsave(&a->lock, flags);
	uaud_dma_close(a, 0);
	uaud_dma_close(a, DMA_CH_AD);
	spin_unlock_irqrestore(&a->lock, flags);
	uaud_vbc_close(a);
	uaud_restore(a);
	a->powered = false;
	a->fm = false;
}

static void uaud_da_off(struct uaud *a)
{
	unsigned long flags;

	if (!a->da)
		return;
	uaud_codec_da_off(a);
	spin_lock_irqsave(&a->lock, flags);
	uaud_dma_close(a, 0);
	spin_unlock_irqrestore(&a->lock, flags);
	a->da = false;
}

static void uaud_ad_off(struct uaud *a)
{
	unsigned long flags;

	if (!a->ad)
		return;
	spin_lock_irqsave(&a->lock, flags);
	uaud_dma_close(a, DMA_CH_AD);
	spin_unlock_irqrestore(&a->lock, flags);
	mm_update(a->vbc + VBC_FIFO_CTL, VBC_FIFO_AD_ON | VBC_FIFO_AD_DMA, 0);
	if (!a->ad_fm)
		uaud_codec_ad_off(a);
	a->ad = false;
	a->ad_fm = false;
}

/*
 * Record the FM radio (stock ARMVB_FMAd_Play, flags 0x30000080): the AD
 * FIFOs and their DMA while the FM path is on, no codec input. The FIFOs
 * run at the FM path's rate whatever the PCM asked for.
 */
static int uaud_ad_fm_on(struct uaud *a, unsigned int rate)
{
	unsigned long flags;

	if (a->ad)
		return 0;
	spin_lock_irqsave(&a->lock, flags);
	uaud_dma_open(a, DMA_CH_AD);
	spin_unlock_irqrestore(&a->lock, flags);
	a->ad = true;
	a->ad_fm = true;
	a->ad_rate = rate;
	dev_info(a->dev, "recording the FM input (VBC %u Hz)\n", a->rate);
	return 0;
}

/* Everything off (FM changes, errors). */
static void uaud_power_off(struct uaud *a)
{
	uaud_ad_off(a);
	uaud_da_off(a);
	if (a->powered)
		uaud_common_off(a);
}

/* DAC and speaker for the PCM (DMA) or the FM input, at uaud_rates[idx]. */
static int uaud_da_on(struct uaud *a, bool fm, unsigned int idx)
{
	unsigned long flags;
	const char *why;
	int ret = 0;

	why = uaud_foreign(a);
	if (why) {
		dev_warn(a->dev, "%s busy: %s (a call?)\n",
			 fm ? "FM" : "playback", why);
		return -EBUSY;
	}
	if (a->da && a->rate == uaud_rates[idx])
		return 0;
	uaud_da_off(a);
	if (!a->powered)
		ret = uaud_common_on(a, fm, uaud_rate_code[idx], false);
	if (!ret) {
		if (!fm) {
			spin_lock_irqsave(&a->lock, flags);
			uaud_dma_open(a, 0);
			spin_unlock_irqrestore(&a->lock, flags);
		}
		a->da = true;
		a->rate = uaud_rates[idx];
		ret = uaud_codec_da_on(a, uaud_rate_code[idx]) ? -EIO : 0;
	}
	if (ret) {
		uaud_da_off(a);
		if (!a->ad && a->powered)
			uaud_common_off(a);
	}
	return ret;
}

/* ADC and microphone at @rate (a multiple of 4000). */
static int uaud_ad_on(struct uaud *a, unsigned int rate)
{
	unsigned long flags;
	const char *why;
	bool snap;
	int ret = 0;

	if (a->ad && a->ad_rate == rate)
		return 0;
	uaud_ad_off(a);
	why = uaud_foreign(a);
	if (why) {
		dev_warn(a->dev, "microphone busy: %s (a call?)\n", why);
		return -EBUSY;
	}
	snap = !a->powered;
	if (!a->powered)
		ret = uaud_common_on(a, false, 0, snap);
	if (!ret) {
		spin_lock_irqsave(&a->lock, flags);
		uaud_dma_open(a, DMA_CH_AD);
		spin_unlock_irqrestore(&a->lock, flags);
		a->ad = true;
		a->ad_rate = rate;
		ret = uaud_codec_ad_on(a, rate / 4000) ? -EIO : 0;
	}
	if (ret) {
		uaud_ad_off(a);
		if (!a->da && a->powered)
			uaud_common_off(a);
	}
	return ret;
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

static int uaud_pcm_open(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	struct snd_pcm_runtime *rt = ss->runtime;
	bool cap = ss->stream == SNDRV_PCM_STREAM_CAPTURE;
	void *scratch = NULL;
	dma_addr_t scratch_phys = 0;
	int ret;

	rt->hw = uaud_hw;
	ret = snd_pcm_hw_constraint_list(rt, 0, SNDRV_PCM_HW_PARAM_RATE,
					 cap ? &uaud_ad_rate_list : &uaud_rate_list);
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
	if (cap) {
		/* the AD channel that is not recorded runs into this */
		scratch = dma_alloc_coherent(a->dev, UAUD_BUF_MAX, &scratch_phys, GFP_KERNEL);
		if (!scratch)
			return -ENOMEM;
	}
	mutex_lock(&a->pwr);
	/* the FM radio has the DA side; capture then records the radio */
	ret = a->fm && !cap ? -EBUSY : 0;
	if (!ret) {
		unsigned long flags;

		spin_lock_irqsave(&a->lock, flags);
		if (cap)
			a->cs = ss;
		else
			a->ss = ss;
		spin_unlock_irqrestore(&a->lock, flags);
		if (cap) {
			a->scratch = scratch;
			a->scratch_phys = scratch_phys;
			scratch = NULL;
		}
	}
	mutex_unlock(&a->pwr);
	if (scratch)
		dma_free_coherent(a->dev, UAUD_BUF_MAX, scratch, scratch_phys);
	return ret;
}

static int uaud_pcm_close(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	void *scratch = NULL;
	dma_addr_t scratch_phys = 0;
	unsigned long flags;

	mutex_lock(&a->pwr);
	if (ss->stream == SNDRV_PCM_STREAM_CAPTURE) {
		if (a->ad && call_check &&
		    readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP) {
			/* a call took the VBC meanwhile: leave the codec to it */
			dev_warn(a->dev, "VBC handed over during capture; codec left alone\n");
			spin_lock_irqsave(&a->lock, flags);
			a->crunning = false;
			uaud_dma_close(a, DMA_CH_AD);
			spin_unlock_irqrestore(&a->lock, flags);
			a->ad = false;
			a->ad_fm = false;
			if (!a->da) {
				a->powered = false;
				a->snap_valid = false;
			}
		}
		uaud_ad_off(a);
		if (!a->da && !a->fm && a->powered)
			uaud_common_off(a);
		spin_lock_irqsave(&a->lock, flags);
		a->crunning = false;
		a->cs = NULL;
		spin_unlock_irqrestore(&a->lock, flags);
		a->cbuf_area = NULL;
		scratch = a->scratch;
		scratch_phys = a->scratch_phys;
		a->scratch = NULL;
	} else {
		if (!a->fm) {
			if ((a->da || (!a->ad && a->powered)) && call_check &&
			    readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP) {
				/* a call took the VBC meanwhile: leave the codec to it */
				dev_warn(a->dev, "VBC handed over during playback; codec left alone\n");
				spin_lock_irqsave(&a->lock, flags);
				a->running = false;
				uaud_dma_close(a, 0);
				spin_unlock_irqrestore(&a->lock, flags);
				a->da = false;
				if (!a->ad) {
					a->powered = false;
					a->snap_valid = false;
				}
			}
			uaud_da_off(a);
			if (!a->ad && a->powered)
				uaud_common_off(a);
		}
		spin_lock_irqsave(&a->lock, flags);
		a->running = false;
		a->ss = NULL;
		spin_unlock_irqrestore(&a->lock, flags);
	}
	/* Wait for any in-flight uaud_irq() calling snd_pcm_period_elapsed(). */
	synchronize_irq(a->irq);
	mutex_unlock(&a->pwr);
	if (scratch)
		dma_free_coherent(a->dev, UAUD_BUF_MAX, scratch, scratch_phys);
	return 0;
}

static int uaud_pcm_hw_free(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);

	if (ss->stream == SNDRV_PCM_STREAM_CAPTURE) {
		mutex_lock(&a->pwr);
		a->cbuf_area = NULL;
		mutex_unlock(&a->pwr);
	}
	return 0;
}

static int uaud_pcm_sync_stop(struct snd_pcm_substream *ss)
{
	struct uaud *a = snd_pcm_substream_chip(ss);

	synchronize_irq(a->irq);
	if (ss->stream == SNDRV_PCM_STREAM_CAPTURE) {
		mutex_lock(&a->pwr);
		a->cbuf_area = NULL;
		mutex_unlock(&a->pwr);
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

	if (ss->stream == SNDRV_PCM_STREAM_CAPTURE) {
		if (rt->rate % 4000 || rt->rate < 8000 || rt->rate > 48000)
			return -EINVAL;
		mutex_lock(&a->pwr);
		spin_lock_irqsave(&a->lock, flags);
		a->cbuf_phys = rt->dma_addr;
		a->cbuf_bytes = snd_pcm_lib_buffer_bytes(ss);
		a->cperiod_bytes = snd_pcm_lib_period_bytes(ss);
		a->cpos[0] = 0;
		a->cpos[1] = 0;
		a->cside = mic_side & 1;
		spin_unlock_irqrestore(&a->lock, flags);
		ret = a->fm ? uaud_ad_fm_on(a, rt->rate) : uaud_ad_on(a, rt->rate);
		a->cbuf_area = ret ? NULL : rt->dma_area;
		mutex_unlock(&a->pwr);
		return ret;
	}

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
	ret = a->fm ? -EBUSY : uaud_da_on(a, false, i);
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
	if (!(call_check && (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)))
		mm_update(a->vbc + VBC_FIFO_CTL, 0x300, 0);
}

/*
 * Capture start, as stock 0x81809f6c: AD FIFO levels, then per channel
 * the transaction (0x81808f14), its DMA request and the AD FIFO.
 */
static void uaud_cstart(struct uaud *a)
{
	unsigned int ch;

	uaud_vbc_levels(a, VBC_AD_LVL);
	for (ch = DMA_CH_AD; ch < DMA_CH_AD + 2; ch++)
		uaud_dma_arm(a, ch);
	mm_update(a->vbc + VBC_FIFO_CTL, 0, VBC_FIFO_AD_DMA);
	mm_update(a->vbc + VBC_FIFO_CTL, 0, VBC_FIFO_AD_ON);
	a->crunning = true;
}

static void uaud_cstop(struct uaud *a)
{
	a->crunning = false;
	uaud_dma_stop(a, DMA_CH_AD);
	uaud_dma_stop(a, DMA_CH_AD + 1);
	if (!(call_check && (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)))
		mm_update(a->vbc + VBC_FIFO_CTL, VBC_FIFO_AD_DMA, 0);
}

static int uaud_pcm_trigger(struct snd_pcm_substream *ss, int cmd)
{
	struct uaud *a = snd_pcm_substream_chip(ss);
	bool cap = ss->stream == SNDRV_PCM_STREAM_CAPTURE;
	unsigned long flags;
	int ret = 0;

	spin_lock_irqsave(&a->lock, flags);
	switch (cmd) {
	case SNDRV_PCM_TRIGGER_START:
		if (cap ? !a->ad : !a->da || a->fm)
			ret = -EIO;
		else if (cap)
			uaud_cstart(a);
		else
			uaud_start(a);
		break;
	case SNDRV_PCM_TRIGGER_STOP:
		if (cap && a->ad)
			uaud_cstop(a);
		else if (!cap && a->da && !a->fm)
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
	bool cap = ss->stream == SNDRV_PCM_STREAM_CAPTURE;
	unsigned int pos, period, bytes, reg, ch;
	unsigned long flags;
	u32 addr, base;

	spin_lock_irqsave(&a->lock, flags);
	if (cap) {
		ch = DMA_CH_AD + a->cside;
		pos = a->cpos[a->cside];
		period = a->cperiod_bytes;
		bytes = a->cbuf_bytes;
		base = a->cbuf_phys;
		reg = CHN_DES;
	} else {
		ch = 0;
		pos = a->pos[0];
		period = a->period_bytes;
		bytes = a->buf_bytes;
		base = a->buf_phys;
		reg = CHN_SRC;
	}
	if (cap ? a->crunning : a->running) {
		/* the channel's buffer-side address counts up as it transfers */
		addr = readl_relaxed(a->dma + DMA_CHN(ch) + reg) - base;
		if (addr >= pos && addr <= pos + period)
			pos = addr;
	}
	spin_unlock_irqrestore(&a->lock, flags);
	if (pos >= bytes)
		pos = 0;
	return bytes_to_frames(ss->runtime, pos);
}

static const struct snd_pcm_ops uaud_pcm_ops = {
	.open = uaud_pcm_open,
	.close = uaud_pcm_close,
	.hw_free = uaud_pcm_hw_free,
	.prepare = uaud_pcm_prepare,
	.trigger = uaud_pcm_trigger,
	.sync_stop = uaud_pcm_sync_stop,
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

	mutex_lock(&a->pwr);
	n += sysfs_emit_at(buf, n,
			   "powered %d running %d rate %u irqs %lu cfg_errs %lu spurious %lu adi_timeouts %lu\n",
			   a->powered, a->running, a->rate, a->irqs, a->cfg_errs,
			   a->spurious, a->adi.timeouts);
	n = uaud_dump_adi(a, buf, n, "ana", ANA(0), ANA(0x80));
	n = uaud_dump_adi(a, buf, n, "cfga", 0x40608800u, 0x40608840u);
	n = uaud_dump_adi(a, buf, n, "glb", 0x40608c00u, 0x40608c18u);
	n = uaud_dump_mm(buf, n, "apb", a->apb, 0x00, 0x30);
	/* AP DMA only answers with AHB_EB_DMA clocked (stock turns it off after a call) */
	if (readl_relaxed(a->ahb) & AHB_EB_DMA) {
		n = uaud_dump_mm(buf, n, "dma0", a->dma + DMA_CHN(0), 0x00, 0x40);
		n = uaud_dump_mm(buf, n, "dma1", a->dma + DMA_CHN(1), 0x00, 0x40);
	}
	/* the VBC and the codec's digital part only answer with their clocks on */
	if (a->powered) {
		n = uaud_dump_mm(buf, n, "aud", a->aud, 0x00, 0x40);
		n = uaud_dump_mm(buf, n, "vbc", a->vbc, 0x00, 0x100);
	}
	mutex_unlock(&a->pwr);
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
	mutex_lock(&a->pwr);
	if (a->da && call_check &&
	    (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)) {
		mutex_unlock(&a->pwr);
		return -EBUSY;
	}
	spk_gain = v;
	if (a->da) {
		a->adi_err = 0;
		uaud_speaker_gain(a);
	}
	v = a->da && a->adi_err;
	mutex_unlock(&a->pwr);
	return v ? -EIO : count;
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
		if (a->fm) {
			if (call_check &&
			    (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)) {
				unsigned long flags;

				dev_warn(dev, "VBC handed over during FM; codec left alone\n");
				spin_lock_irqsave(&a->lock, flags);
				a->crunning = false;
				uaud_dma_close(a, DMA_CH_AD);
				spin_unlock_irqrestore(&a->lock, flags);
				a->ad = false;
				a->ad_fm = false;
				a->da = false;
				a->fm = false;
				a->powered = false;
				a->snap_valid = false;
			} else {
				uaud_power_off(a);
			}
		}
	} else if (a->ss) {
		ret = -EBUSY;		/* playback stream open; try again after it closes */
	} else if (a->cs) {
		ret = -EBUSY;		/* the microphone is recording */
	} else if (!a->fm || a->rate != v) {
		const char *why = uaud_foreign(a);

		if (why) {
			dev_warn(dev, "FM busy: %s (a call?)\n", why);
			ret = -EBUSY;
		} else {
			uaud_power_off(a);
			ret = uaud_da_on(a, true, i);
			if (!ret) {
				/* nothing triggers this path: unmute the DAC now (codec ioctl 2) */
				mm_update(a->aud + AUD_DAC_CTL, 0, AUD_DAC_RAMP);
				mm_update(a->aud + AUD_DAC_CTL, AUD_DAC_MUTE, 0);
				dev_info(dev, "FM path on (DAC %u Hz, speaker)\n", v);
			}
		}
	}
	mutex_unlock(&a->pwr);
	return ret ? ret : count;
}
static DEVICE_ATTR_RW(fm);

/* Largest and mean |sample| of one period of S16 samples. */
static void uaud_level(const s16 *p, unsigned int n, unsigned int *peak, unsigned int *mean)
{
	unsigned long sum = 0;
	unsigned int i, m = 0;

	for (i = 0; i < n; i++) {
		unsigned int v = abs((int)p[i]);

		sum += v;
		if (v > m)
			m = v;
	}
	*peak = m;
	*mean = n ? sum / n : 0;
}

/*
 * The microphone's state and the level of the last captured period on
 * both AD channels (RAM only, no register is read): tap the microphone and
 * read it again to see which channel carries it.
 */
static ssize_t mic_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct uaud *a = dev_get_drvdata(dev);
	unsigned int pos[2], period, bytes, side, s, peak, mean;
	unsigned long flags, periods;
	bool running;
	ssize_t n, n0 = 0;

	mutex_lock(&a->pwr);
	if (!a->cs || !a->ad) {
		n = sysfs_emit(buf, "off (AD%u, PGA %u)\n", mic_side & 1, mic_gain & 7);
		goto out;
	}
	if (a->ad_fm)
		n0 = sysfs_emit(buf, "source FM input (VBC %u Hz)\n", a->rate);
	spin_lock_irqsave(&a->lock, flags);
	pos[0] = a->cpos[0];
	pos[1] = a->cpos[1];
	period = a->cperiod_bytes;
	bytes = a->cbuf_bytes;
	side = a->cside;
	running = a->crunning;
	periods = a->cirqs;
	spin_unlock_irqrestore(&a->lock, flags);
	n = n0 + sysfs_emit_at(buf, n0, "on %u Hz, PCM gets AD%u, PGA %u, running %d, periods %lu, cfg_errs %lu\n",
			       a->ad_rate, side, mic_gain & 7, running, periods, a->cfg_errs);
	for (s = 0; s < 2 && bytes && period <= bytes; s++) {
		const u8 *base = s == side ? (running ? a->cbuf_area : NULL)
					   : a->scratch;
		unsigned int last = (pos[s] + bytes - period) % bytes;

		if (!base)
			continue;
		uaud_level((const s16 *)(base + last), period / 2, &peak, &mean);
		n += sysfs_emit_at(buf, n, "AD%u peak %u mean %u\n", s, peak, mean);
	}
out:
	mutex_unlock(&a->pwr);
	return n;
}
static DEVICE_ATTR_RO(mic);

static ssize_t mic_gain_show(struct device *dev, struct device_attribute *attr,
			     char *buf)
{
	return sysfs_emit(buf, "%u\n", mic_gain & 7);
}

static ssize_t mic_gain_store(struct device *dev, struct device_attribute *attr,
			      const char *buf, size_t count)
{
	struct uaud *a = dev_get_drvdata(dev);
	unsigned int v;
	int ret = 0;

	if (kstrtouint(buf, 0, &v) || v > 7)
		return -EINVAL;
	mutex_lock(&a->pwr);
	if (a->ad && call_check &&
	    (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)) {
		mutex_unlock(&a->pwr);
		return -EBUSY;
	}
	mic_gain = v;
	if (a->ad) {
		a->adi_err = 0;
		uaud_mic_gain(a);
		ret = a->adi_err ? -EIO : 0;
	}
	mutex_unlock(&a->pwr);
	return ret ? ret : count;
}
static DEVICE_ATTR_RW(mic_gain);

/*
 * Output route: "speaker" or "headphone" (also 0 / 1). Applies to the PCM
 * and to the FM path, at once when one is playing. Reading prints the route
 * and, while something plays, the output that is on.
 */
static ssize_t route_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct uaud *a = dev_get_drvdata(dev);
	ssize_t n;

	mutex_lock(&a->pwr);
	n = sysfs_emit(buf, "%s", a->hp ? "headphone" : "speaker");
	if (a->da)
		n += sysfs_emit_at(buf, n, " (on: %s)", a->out_hp ? "headphone" : "speaker");
	if (a->hp_cal_ms || a->out_hp)
		n += sysfs_emit_at(buf, n, " dc_cal %u ms", a->hp_cal_ms);
	n += sysfs_emit_at(buf, n, "\n");
	mutex_unlock(&a->pwr);
	return n;
}

static ssize_t route_store(struct device *dev, struct device_attribute *attr,
			   const char *buf, size_t count)
{
	struct uaud *a = dev_get_drvdata(dev);
	bool hp;
	int ret = 0;

	if (sysfs_streq(buf, "headphone") || sysfs_streq(buf, "1"))
		hp = true;
	else if (sysfs_streq(buf, "speaker") || sysfs_streq(buf, "0"))
		hp = false;
	else
		return -EINVAL;
	mutex_lock(&a->pwr);
	if (a->da && a->out_hp != hp && call_check &&
	    (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)) {
		mutex_unlock(&a->pwr);
		return -EBUSY;
	}
	a->hp = hp;
	if (a->da && a->out_hp != hp) {
		a->adi_err = 0;
		if (a->out_hp)
			uaud_hp_off(a);
		else
			uaud_spk_off(a);
		if (!a->adi_err)
			ret = hp ? uaud_hp_on(a) : uaud_spk_on(a);
		if (a->adi_err)
			ret = -EIO;
	}
	mutex_unlock(&a->pwr);
	return ret ? ret : count;
}
static DEVICE_ATTR_RW(route);

static ssize_t hp_gain_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	return sysfs_emit(buf, "%u\n", hp_gain & 0xf);
}

static ssize_t hp_gain_store(struct device *dev, struct device_attribute *attr,
			     const char *buf, size_t count)
{
	struct uaud *a = dev_get_drvdata(dev);
	unsigned int v;
	int ret = 0;

	if (kstrtouint(buf, 0, &v) || v > 15)
		return -EINVAL;
	mutex_lock(&a->pwr);
	if (a->da && a->out_hp && call_check &&
	    (readl_relaxed(a->apb + APB_VBC_CTL) & APB_VBC_AP)) {
		mutex_unlock(&a->pwr);
		return -EBUSY;
	}
	hp_gain = v;
	if (a->da && a->out_hp) {
		a->adi_err = 0;
		uaud_hp_gain(a);
		ret = a->adi_err ? -EIO : 0;
	}
	mutex_unlock(&a->pwr);
	return ret ? ret : count;
}
static DEVICE_ATTR_RW(hp_gain);

static struct attribute *uaud_attrs[] = {
	&dev_attr_route.attr,
	&dev_attr_hp_gain.attr,
	&dev_attr_regs.attr,
	&dev_attr_spk_gain.attr,
	&dev_attr_fm.attr,
	&dev_attr_mic.attr,
	&dev_attr_mic_gain.attr,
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
	a->irq = irq;
	/*
	 * Stock is gone: no channel of the AP DMA may raise the interrupt
	 * until this driver arms one.
	 */
	writel_relaxed(AHB_EB_DMA, a->ahb + AHB_EB_SET);
	for (ch = 0; ch < DMA_CHANNELS; ch++) {
		writel_relaxed(0, a->dma + DMA_CHN(ch) + CHN_INTC);
		uaud_dma_int_clear(a, ch);
	}
	uaud_dma_close(a, 0);
	uaud_dma_close(a, DMA_CH_AD);
	ret = devm_request_irq(dev, irq, uaud_irq, 0, "ums9117-audio", a);
	if (ret)
		return ret;

	ret = snd_pcm_new(card, "IT9220", 0, 1, 1, &pcm);
	if (ret)
		return ret;
	pcm->private_data = a;
	strscpy(pcm->name, "IT9220 speaker and microphone");
	snd_pcm_set_ops(pcm, SNDRV_PCM_STREAM_PLAYBACK, &uaud_pcm_ops);
	snd_pcm_set_ops(pcm, SNDRV_PCM_STREAM_CAPTURE, &uaud_pcm_ops);
	snd_pcm_set_managed_buffer(pcm->streams[SNDRV_PCM_STREAM_PLAYBACK].substream,
				   SNDRV_DMA_TYPE_DEV, dev, UAUD_BUF_MAX, UAUD_BUF_MAX);
	/* the capture buffer is only allocated while recording */
	snd_pcm_set_managed_buffer(pcm->streams[SNDRV_PCM_STREAM_CAPTURE].substream,
				   SNDRV_DMA_TYPE_DEV, dev, 0, UAUD_BUF_MAX);
	strscpy(card->driver, "ums9117-audio");
	strscpy(card->shortname, "IT9220");
	strscpy(card->longname, "itel IT9220 loudspeaker and microphone (UMS9117 VBC, SC2720 codec)");
	ret = snd_card_register(card);
	if (ret)
		return ret;
	dev_info(dev, "speaker PCM ready (gain %u, PA fields %s)\n", spk_gain & 0xf,
		 pa_cfg < 0 ? "as found" : "from pa_cfg");
	dev_info(dev, "microphone PCM ready (AD%u, PGA %u)\n", mic_side & 1, mic_gain & 7);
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
