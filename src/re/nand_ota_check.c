/*
 * PC build of the SPI-NAND driver's sequences
 * (os/linux/kernel/drivers/itel/ums9117-nand-seq.h) against a recording
 * register file. Prints JSON for src/re/nand_ota_check.py:
 *
 *   { "<op>": {"w": [[off, val], ...]   writes outside the micro-code RAM
 *              "ucode": [[op, ...], ...] the micro-program at each start
 *              "ret": n }, ... , "spare": "hex" }
 *
 *   nand_ota_check BLOCK PAGE MAIN SPARE ST_READ WSPARE ST_WRITE
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;

struct un_hw {
	u32 reg[0x400];
	int first;
};

static unsigned long ms;

static unsigned long un_ms(void)
{
	return ms++;
}

static u32 un_r(struct un_hw *hw, u32 off)
{
	if (off == 0x010)
		return hw->reg[off / 4] | 0x01000000u;	/* done, no error */
	return hw->reg[off / 4];
}

static void dump_ucode(struct un_hw *hw)
{
	int i;

	printf("%s[", hw->first ? "" : ",");
	for (i = 0; i < 32; i++) {
		u32 w = hw->reg[(0x220 + 4 * (i / 2)) / 4];
		u32 e = (i & 1) ? w >> 16 : (w & 0xffff);

		printf("%s%u", i ? "," : "", e);
		if (e == 0xf000)
			break;
	}
	printf("]");
	hw->first = 0;
}

static char wbuf[1 << 16];
static size_t wlen;

static void un_w(struct un_hw *hw, u32 off, u32 v)
{
	hw->reg[off / 4] = v;
	if (off >= 0x220 && off < 0x2a0)
		return;
	wlen += snprintf(wbuf + wlen, sizeof(wbuf) - wlen, "%s[%u,%u]",
			 wlen ? "," : "", off, v);
	if (off == 0 && (v & 1))
		dump_ucode(hw);
}

#include "../../os/linux/kernel/drivers/itel/ums9117-nand-seq.h"

static struct un_hw hw;

static void begin(const char *name, int first)
{
	printf("%s\"%s\":{\"ucode\":[", first ? "" : ",", name);
	hw.first = 1;
	wlen = 0;
	wbuf[0] = 0;
}

static void end(int ret)
{
	printf("],\"w\":[%s],\"ret\":%d}\n", wbuf, ret);
}

int main(int argc, char **argv)
{
	u32 blk, row, main_dma, spare, st, wspare, wst;
	u8 a, b, spbuf[UN_SPARE];
	unsigned int i;

	if (argc != 8)
		return 2;
	blk = strtoul(argv[1], 0, 0);
	row = blk << UN_PPB_SHIFT | strtoul(argv[2], 0, 0);
	main_dma = strtoul(argv[3], 0, 0);
	spare = strtoul(argv[4], 0, 0);
	st = strtoul(argv[5], 0, 0);
	wspare = strtoul(argv[6], 0, 0);
	wst = strtoul(argv[7], 0, 0);

	printf("{");
	begin("id_op", 1);
	end(un_read_id(&hw, &a, &b));
	begin("getf_b0", 0);
	end(un_get_feature(&hw, FEAT_CFG, &a));
	begin("setf_b0_9", 0);
	end(un_set_feature(&hw, FEAT_CFG, 9));
	begin("status", 0);
	end(un_status(&hw, &a));
	begin("read", 0);
	end(un_read_page(&hw, row, main_dma, spare, st, 1, 1));
	begin("read_locked", 0);
	end(un_read_page(&hw, row, main_dma, spare, st, 1, 0));
	begin("raw", 0);
	end(un_read_page(&hw, row, main_dma, spare, st, 0, 1));
	begin("write", 0);
	end(un_program_page(&hw, row, main_dma, wspare, wst));
	begin("erase", 0);
	end(un_erase_block(&hw, blk, &a));
	/* the range lock: none of these may touch a register */
	begin("refused", 0);
	{
		u32 rows[] = { 0, (UN_UI_FIRST - 1) << 6 | 63, (UN_UI_LAST + 1) << 6,
			       0xf0u << 6, 0x3feu << 6, 0x1000000u | UN_UI_FIRST << 6 };
		u32 blks[] = { 0, 1, 2, 3, 4, 0xf0, UN_UI_FIRST - 1, UN_UI_LAST + 1,
			       0x3ff, 0x400, 0x4000160u, 0xffffffffu };
		int bad = 0;

		for (i = 0; i < sizeof(rows) / sizeof(rows[0]); i++)
			bad |= un_program_page(&hw, rows[i], 1, 1, 1) != UN_E_RANGE;
		for (i = 0; i < sizeof(blks) / sizeof(blks[0]); i++)
			bad |= un_erase_block(&hw, blks[i], &a) != UN_E_RANGE;
		end(bad);
	}
	un_fill_spare(spbuf);
	printf(",\"spare\":\"");
	for (i = 0; i < UN_SPARE; i++)
		printf("%02x", spbuf[i]);
	printf("\"}\n");
	return 0;
}
