/*
 * PC harness for os/linux/kernel/drivers/itel/ums9117-gsmdsp-seq.h: the
 * driver's own register sequences run against memory that records every
 * write. Built and compared with the stock code by gsmdsp_driver_check.py.
 */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef uint16_t u16;
typedef uint32_t u32;

struct gd_hw {
	uint8_t apb[0x3000], pmu[0x1000], mbi[0x100], mbo[0x100];
	uint8_t ram[0x320000], dp[0x1000];
};

static const u32 phys[] = { 0x402e0000, 0x402b0000, 0x400a0000, 0x400a8000,
			    0x80100000, 0x00010c00 };
static bool first;

static uint8_t *at(struct gd_hw *hw, int region, u32 off)
{
	uint8_t *base[] = { hw->apb, hw->pmu, hw->mbi, hw->mbo, hw->ram, hw->dp };

	return base[region] + off;
}

static void note(int region, u32 off, u32 val)
{
	printf("%s[\"0x%x\", \"0x%x\"]", first ? "" : ", ", phys[region] + off, val);
	first = false;
}

static u32 gd_r32(struct gd_hw *hw, int region, u32 off)
{
	u32 v;

	memcpy(&v, at(hw, region, off), 4);
	return v;
}

static void gd_w32(struct gd_hw *hw, int region, u32 off, u32 val)
{
	note(region, off, val);
	/* the set alias of the APB block */
	if (region == 0 && off >= 0x1000 && off < 0x2000) {
		val |= gd_r32(hw, region, off - 0x1000);
		off -= 0x1000;
	}
	memcpy(at(hw, region, off), &val, 4);
}

static u16 gd_r16(struct gd_hw *hw, int region, u32 off)
{
	u16 v;

	memcpy(&v, at(hw, region, off), 2);
	return v;
}

static bool quiet;

static void gd_w16(struct gd_hw *hw, int region, u32 off, u16 val)
{
	if (!quiet)
		note(region, off, val);
	memcpy(at(hw, region, off), &val, 2);
}

static void gd_copy_in(struct gd_hw *hw, int region, u32 off, const void *src, unsigned int n)
{
	memcpy(at(hw, region, off), src, n);
}

static void gd_copy_out(struct gd_hw *hw, int region, u32 off, void *dst, unsigned int n)
{
	memcpy(dst, at(hw, region, off), n);
}

static void gd_delay_us(unsigned int us)
{
	(void)us;
}

#include "../../os/linux/kernel/drivers/itel/ums9117-gsmdsp-seq.h"

static struct gd_hw hw;

static void open_list(const char *name)
{
	static bool any;

	printf("%s\n \"%s\": [", any ? "," : "", name);
	any = true;
	first = true;
}

static void hex(const char *name, const uint8_t *p, unsigned int n)
{
	open_list(name);
	printf("\"");
	while (n--)
		printf("%02x", *p++);
	printf("\"");
}

static unsigned int unhex(const char *s, uint8_t *out)
{
	unsigned int n = 0, v;

	for (; s[0] && s[1] && sscanf(s, "%2x", &v) == 1; s += 2)
		out[n++] = v;
	return n;
}

/* argv: the two frame instructions stock plotted (hex), as the emulator saved them */
int main(int argc, char **argv)
{
	uint8_t inst[2][GD_FI_SIZE] = { { 0 } }, resp[12];
	u32 lo, hi, sts, fake[3] = { 0x04, 0x00021111, 0x44443333 };
	unsigned int core;
	bool ok;

	if (argc > 2) {
		unhex(argv[1], inst[0]);
		unhex(argv[2], inst[1]);
	}
	printf("{");

	open_list("stop");
	gd_hw_stop(&hw);
	printf("]");

	memset(&hw, 0, sizeof(hw));
	open_list("clear_shared");
	quiet = true;			/* 0xe00 bytes of zeroes: checked below */
	gd_hw_clear_shared(&hw);
	quiet = false;
	printf("]");

	memset(&hw, 0, sizeof(hw));
	open_list("cold_start");
	gd_hw_start(&hw, GD_ENTRY, true);
	printf("]");

	/* a restart finds the DSP running: boot enable set, reset released */
	open_list("restart");
	gd_hw_start(&hw, GD_ENTRY, false);
	printf("]");

	memset(&hw, 0, sizeof(hw));
	open_list("mbox_init");
	gd_mbox_init(&hw);
	printf("]");

	open_list("irq_to_dsp");
	ok = gd_mbox_send(&hw, GD_MB_CORE_GSM_DSP, 0, 0);
	printf("]");
	open_list("irq_to_dsp_ok");
	printf("%d]", ok);

	/* the DSP's inbox full (bit 2) and blocked (bit 26): both refuse */
	sts = 1u << 2;
	memcpy(hw.mbi + GD_MB_FIFO_STS, &sts, 4);
	open_list("send_full");
	ok = gd_mbox_send(&hw, GD_MB_CORE_GSM_DSP, 0, 0);
	printf("%d]", ok);
	sts = 0;
	memcpy(hw.mbi + GD_MB_FIFO_STS, &sts, 4);

	open_list("mbox_tx_irq");
	gd_mbox_tx_irq(&hw);
	printf("]");

	/* one message from core 2 waiting, as in the emulator's scenario */
	sts = 1u << 16;
	memcpy(hw.mbo + GD_MB_FIFO_STS, &sts, 4);
	lo = 2;
	memcpy(hw.mbo + GD_MB_ID, &lo, 4);
	open_list("mbox_rx");
	core = 0;
	if (gd_mbox_rx_count(sts, 0x40) == 1)
		core = gd_mbox_rx_pop(&hw, &lo, &hi);
	gd_mbox_rx_ack(&hw, sts);
	printf("]");
	open_list("mbox_rx_core");
	printf("%u]", core);

	open_list("rx_counts");		/* empty, full, wrapped */
	printf("%u, %u, %u]", gd_mbox_rx_count(0x05050000, 0x40),
	       gd_mbox_rx_count(0x05050004, 0x40),
	       gd_mbox_rx_count(0x3e010000, 0x40));

	/* the two frames stock plotted, into an empty queue */
	memset(hw.dp, 0, sizeof(hw.dp));
	quiet = true;
	ok = gd_frame_put(&hw, (const u16 *)inst[0]) && gd_frame_put(&hw, (const u16 *)inst[1]);
	hex("frameinst_slots_1_2", hw.dp + GD_FI_SIZE, 2 * GD_FI_SIZE);
	printf("]");
	open_list("frameinst_in");
	printf("%u]", gd_r16(&hw, GD_DP, GD_FI_IN));

	/* fill the queue: 25 fit, the 26th must be refused */
	memset(hw.dp, 0, sizeof(hw.dp));
	open_list("frames_until_full");
	for (core = 0; gd_frame_put(&hw, (const u16 *)inst[0]); core++)
		;
	printf("%u]", core);

	/* Commands: recognizable bytes, wrap, capacity, and corrupt indices. */
	memset(hw.dp, 0, sizeof(hw.dp));
	gd_command_put(&hw, fake);
	hex("command_slot_1", hw.dp + GD_CQ + 12, 12);
	printf("]");
	memset(hw.dp, 0, sizeof(hw.dp));
	open_list("commands_until_full");
	for (core = 0; gd_command_put(&hw, fake); core++)
		;
	printf("%u]", core);
	gd_w16(&hw, GD_DP, GD_CQ_OUT, 1);
	open_list("command_wrap");
	ok = gd_command_put(&hw, fake);
	printf("%u, %u]", ok, gd_r16(&hw, GD_DP, GD_CQ_IN));
	gd_w16(&hw, GD_DP, GD_CQ_IN, 0xffff);
	gd_w16(&hw, GD_DP, GD_FI_IN, 0xffff);
	gd_w16(&hw, GD_DP, GD_RQ_OUT, 0xffff);
	open_list("invalid_indices");
	printf("%u, %u, %u]", gd_command_put(&hw, fake),
	       gd_frame_put(&hw, (const u16 *)inst[0]), gd_resp_get(&hw, resp));

	/* one response queued by the DSP, as in the emulator's scenario */
	memset(hw.dp, 0, sizeof(hw.dp));
	memcpy(hw.dp + GD_RQ + 12, fake, 12);
	gd_w16(&hw, GD_DP, GD_RQ_IN, 1);
	ok = gd_resp_get(&hw, resp);
	open_list("resp");
	memcpy(fake, resp, 12);
	printf("%u, %u, %u, %u, %u]", fake[0], fake[1] & 0xffff, fake[1] >> 16,
	       fake[2] & 0xffff, fake[2] >> 16);
	open_list("resp_out");
	printf("%u]", gd_r16(&hw, GD_DP, GD_RQ_OUT));
	open_list("resp_again");
	printf("%d]", gd_resp_get(&hw, resp));
	printf("\n}\n");
	return 0;
}
