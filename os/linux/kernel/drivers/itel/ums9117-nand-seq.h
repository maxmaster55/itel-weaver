/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * The register sequences of the IT9220 SPI-NAND driver (ums9117-nand.c),
 * kept apart from the Linux glue so the same source runs on the PC:
 * src/re/nand_ota_check.c builds this file against a recording register
 * file and src/re/nand_ota_check.py compares what it writes with what the
 * stock FDL2 (work/loaders/fdl2.bin, the loader that wrote every UserImg so
 * far) writes for the same operation, run in Unicorn by
 * src/re/nand_ota_emu.py. docs/boot-flash-recovery.md.
 *
 * The includer provides
 *   u32  un_r(struct un_hw *hw, u32 off);          controller 0x21a00000
 *   void un_w(struct un_hw *hw, u32 off, u32 v);
 *   unsigned long un_ms(void);                      a millisecond clock
 * and the kernel's (or its own) u8/u16/u32 types.
 *
 * Every function mirrors one stock function, write for write, in the same
 * order (FDL2 addresses in the comments). The only deliberate difference:
 * un_read_page() can skip the stock "set feature A0 = 0" (block protection
 * off) with unlock = 0, so a read-only kernel never changes the chip's write
 * protection.
 *
 * SAFETY: un_program_page() and un_erase_block() check the row/block
 * against the compiled-in UserImg range (UN_UI_FIRST..UN_UI_LAST) before
 * they touch a single register and return UN_E_RANGE otherwise. That is the
 * lowest level of the driver: nothing else in it sends a program (0x10) or
 * erase (0xd8) command.
 */
#ifndef UMS9117_NAND_SEQ_H
#define UMS9117_NAND_SEQ_H

/* registers (0x21a00000) */
#define UN_START	0x000	/* ECC code | 1 = go, 2 = abort */
#define UN_CFG0		0x004
#define UN_CFG1		0x008
#define UN_CFG2		0x00c
#define UN_INT		0x010	/* bit 24 done, bit 27 error, |= 0xf00 clears */
#define  UN_INT_DONE	0x01000000u
#define  UN_INT_ERR	0x08000000u
#define  UN_INT_CLR	0x00000f00u
#define UN_F8		0x0f8
#define UN_CS		0x190
#define UN_RXBYTES	0x19c	/* bytes read by 0x1000 micro-ops */
#define UN_MAIN_HI	0x200
#define UN_MAIN_LO	0x204
#define UN_SPARE_HI	0x208
#define UN_SPARE_LO	0x20c
#define UN_STAT_HI	0x210
#define UN_STAT_LO	0x214
#define UN_UCODE	0x220	/* 16-bit micro-ops, two per word */
#define UN_UCODE_MAX	32

/* micro-ops (0x00xx: send byte xx) */
#define UO_RXBYTE	0x1000
#define UO_MAIN_WR	0x2200	/* x4 data from the main DMA buffer */
#define UO_MAIN_RD	0x3200
#define UO_SPARE_WR	0x4200
#define UO_SPARE_RD	0x5200
#define UO_DUMMY	0x6000
#define UO_END		0xe000	/* end of one SPI transaction (CS up) */
#define UO_POLL		0xe001	/* repeat the last transaction until ready */
#define UO_POLL_PROG	0xe201
#define UO_DONE		0xf000

/* SPI NAND commands */
#define SN_READ_ID	0x9f
#define SN_GET_FEAT	0x0f
#define SN_SET_FEAT	0x1f
#define SN_PAGE_READ	0x13
#define SN_READ_X4	0x6b
#define SN_WREN		0x06
#define SN_LOAD_X4	0x32
#define SN_LOAD_RAND_X4	0x34
#define SN_PROG_EXEC	0x10
#define SN_ERASE	0xd8
#define FEAT_PROT	0xa0
#define FEAT_CFG	0xb0
#define FEAT_STATUS	0xc0
#define  ST_OIP		0x01
#define  ST_E_FAIL	0x04
#define  ST_P_FAIL	0x08

/*
 * Geometry: every SPI entry of the stock chip table (FDL2 0x80110940) has
 * 2048 + 64 byte pages as 2 x (1024 + 32) sectors, 64 pages per block,
 * 12-bit BCH, 3 row address bytes. The values below are for that geometry
 * only; the driver refuses any other chip.
 */
#define UN_PAGE		2048
#define UN_SECT		1024
#define UN_SPP		2
#define UN_SPARE_SECT	32
#define UN_SPARE	(UN_SPP * UN_SPARE_SECT)
#define UN_PPB_SHIFT	6
#define UN_PPB		(1 << UN_PPB_SHIFT)
#define UN_BLOCK	(UN_PAGE * UN_PPB)
#define UN_ECC_CODE	0x2000	/* FDL2 0x80101248: 12-bit BCH */
#define UN_REFRESH	4	/* corrected bits that ask for a rewrite */

/* the only blocks this driver can ever program or erase: UserImg */
#define UN_UI_FIRST	0x160u
#define UN_UI_LAST	0x1ebu
#define UN_UI_BLOCKS	(UN_UI_LAST - UN_UI_FIRST + 1)	/* 140 = 0x1180000 bytes */

/* results */
#define UN_OK		0
#define UN_E_TIMEOUT	1
#define UN_E_UNCORR	3	/* status: ECC uncorrectable / erase-program fail */
#define UN_E_IO		5	/* controller error bit, or chip status fail */
#define UN_E_RANGE	6	/* refused: outside UserImg */

/* per-sector result of a page read (stock 0x80101310) */
#define UN_SECT_OK	0
#define UN_SECT_REFRESH	2
#define UN_SECT_UNCORR	3
#define UN_SECT_ERASED	8

struct un_ucode {
	unsigned int n;
};

/* 0x80100a2c: one micro-op, read-modify-write of its half word */
static inline void un_push(struct un_hw *hw, struct un_ucode *u, u32 op)
{
	u32 off = UN_UCODE + 4 * (u->n >> 1);
	u32 v = un_r(hw, off);

	if (u->n & 1)
		v = (v & 0xffffu) | (op << 16);
	else
		v = op | (v & 0xffff0000u);
	un_w(hw, off, v);
	u->n++;
}

/* 0x801008f0(0x6f) */
static inline void un_intclr(struct un_hw *hw)
{
	un_w(hw, UN_INT, un_r(hw, UN_INT) | UN_INT_CLR);
}

/* 0x80100934(1): wait for done, 5 s */
static inline int un_wait(struct un_hw *hw)
{
	unsigned long t0 = un_ms();
	int done = 0, err = 0, rc = UN_OK;

	while (!done) {
		u32 v;

		if (un_ms() - t0 >= 5000)
			break;
		v = un_r(hw, UN_INT);
		if (v & UN_INT_DONE)
			done = 1;
		if (v & UN_INT_ERR) {
			err = 1;
			break;
		}
	}
	if (err || !done) {
		un_w(hw, UN_START, 2);
		un_intclr(hw);
		rc = err ? UN_E_IO : UN_E_TIMEOUT;
	}
	un_intclr(hw);
	return rc;
}

/* 0x80100c60: READ ID; *mid = 0x19c, *did = 0x19d */
static inline int un_read_id(struct un_hw *hw, u8 *mid, u8 *did)
{
	struct un_ucode u = { 0 };
	int rc;
	u32 v;

	un_w(hw, UN_CFG0, 2);
	un_w(hw, UN_F8, un_r(hw, UN_F8) | 2);
	un_w(hw, UN_CFG1, 0x3000);
	un_w(hw, UN_CS, un_r(hw, UN_CS) | 0);
	un_push(hw, &u, SN_READ_ID);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, 1);
	rc = un_wait(hw);
	v = un_r(hw, UN_RXBYTES);
	*mid = v & 0xff;
	*did = (v >> 8) & 0xff;
	return rc;
}

/* 0x80100d3c: GET FEATURE */
static inline int un_get_feature(struct un_hw *hw, u8 reg, u8 *val)
{
	struct un_ucode u = { 0 };
	int rc;

	un_w(hw, UN_CFG0, 2);
	un_w(hw, UN_CFG1, 0x3000);
	un_w(hw, UN_F8, 2);
	un_push(hw, &u, SN_GET_FEAT);
	un_push(hw, &u, reg);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, 1);
	rc = un_wait(hw);
	*val = un_r(hw, UN_RXBYTES) & 0xff;
	return rc;
}

/* 0x80100df0: SET FEATURE (A0 protection, B0 configuration; never C0) */
static inline int un_set_feature(struct un_hw *hw, u8 reg, u8 val)
{
	struct un_ucode u = { 0 };

	un_w(hw, UN_CFG0, 2);
	un_w(hw, UN_CFG1, 0x3000);
	un_w(hw, UN_CS, un_r(hw, UN_CS) | 0);
	un_w(hw, UN_F8, 2);
	un_push(hw, &u, SN_SET_FEAT);
	un_push(hw, &u, reg);
	un_push(hw, &u, val);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, 1);
	return un_wait(hw);
}

/* 0x80100bbc: chip status after erase/program: 0, UN_E_IO or UN_E_UNCORR */
static inline int un_status(struct un_hw *hw, u8 *st)
{
	struct un_ucode u = { 0 };
	int rc;

	un_w(hw, UN_CFG0, 0x8002);
	un_w(hw, UN_CFG1, 0x3000);
	un_push(hw, &u, SN_GET_FEAT);
	un_push(hw, &u, FEAT_STATUS);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, 1);
	rc = un_wait(hw);
	*st = un_r(hw, UN_RXBYTES) & 0xff;
	if (rc)
		return rc;
	if (*st & (ST_OIP | ST_E_FAIL | ST_P_FAIL))
		return UN_E_IO;
	if (*st & 0x20)
		return UN_E_UNCORR;
	return UN_OK;
}

/* page read + wait-ready, shared by read and program (0x80101310 / 0x801019e0) */
static inline void un_push_load(struct un_hw *hw, struct un_ucode *u, u32 row)
{
	un_push(hw, u, SN_PAGE_READ);
	un_push(hw, u, (row >> 16) & 0xff);
	un_push(hw, u, (row >> 8) & 0xff);
	un_push(hw, u, row & 0xff);
	un_push(hw, u, UO_END);
	un_push(hw, u, SN_GET_FEAT);
	un_push(hw, u, FEAT_STATUS);
	un_push(hw, u, UO_RXBYTE);
	un_push(hw, u, UO_POLL);
}

/*
 * 0x80101918 -> 0x80101310: read one whole page (both sectors, main and
 * spare) at row = block << 6 | page into the DMA buffers. ecc = 1: BCH on,
 * sect[] gets the per-sector result; ecc = 0: raw (parity bytes as they
 * are). The stock code first sets A0 = 0 (unlock) and B0 = 9; unlock = 0
 * leaves A0 alone.
 *
 * st_dma: 2 x u16 written by the controller; the caller decodes them with
 * un_sect_result() after the DMA.
 */
static inline int un_read_page(struct un_hw *hw, u32 row, u32 main_dma,
			       u32 spare_dma, u32 st_dma, int ecc, int unlock)
{
	struct un_ucode u = { 0 };
	int rc;

	if (unlock) {
		rc = un_set_feature(hw, FEAT_PROT, 0);
		if (rc)
			return rc;
	}
	rc = un_set_feature(hw, FEAT_CFG, 9);
	if (rc)
		return rc;
	un_push_load(hw, &u, row);
	/* spare: column 0x800 | 0x8000 */
	un_w(hw, UN_SPARE_HI, 0);
	un_w(hw, UN_SPARE_LO, spare_dma);
	un_push(hw, &u, SN_READ_X4);
	un_push(hw, &u, 0x88);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, UO_DUMMY);
	un_push(hw, &u, UO_SPARE_RD);
	un_push(hw, &u, UO_END);
	/* main: column 0 | 0x4000 */
	un_w(hw, UN_MAIN_HI, 0);
	un_w(hw, UN_MAIN_LO, main_dma);
	un_push(hw, &u, SN_READ_X4);
	un_push(hw, &u, 0x40);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, UO_DUMMY);
	un_push(hw, &u, UO_MAIN_RD);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	/* (spp - 1) << 24 | 0x40 | 0x30 | (ecc ? 0xc : 0x8) */
	un_w(hw, UN_CFG0, ecc ? 0x0100007cu : 0x01000078u);
	un_w(hw, UN_CFG2, 0x01000004u);
	un_w(hw, UN_STAT_HI, 0);
	un_w(hw, UN_STAT_LO, st_dma);
	un_intclr(hw);
	/* (spare - 1) << 16 | 0x3000 | (sector - 1) */
	un_w(hw, UN_CFG1, 0x001f33ffu);
	un_w(hw, UN_F8, 0x3a);
	un_w(hw, UN_START, UN_ECC_CODE);
	un_w(hw, UN_START, un_r(hw, UN_START) | 1);
	return un_wait(hw);
}

/* the stock per-sector ECC verdict (end of 0x80101310) */
static inline int un_sect_result(u16 v)
{
	if ((~v & 0x3f) == 0)
		return UN_SECT_UNCORR;
	if ((~v & 0x3e) == 0)
		return UN_SECT_ERASED;
	if ((v & 0x3f) >= UN_REFRESH)
		return UN_SECT_REFRESH;
	return UN_SECT_OK;
}

static inline int un_ui_row(u32 row)
{
	u32 blk = row >> UN_PPB_SHIFT;

	return row <= 0xffffffu && blk >= UN_UI_FIRST && blk <= UN_UI_LAST;
}

/*
 * The spare buffer the stock HAL (0x8010cd08) builds when the FTL writes a
 * page of a raw partition such as UserImg: per sector ff (bad-block marker:
 * good), d4 40 (the software ECC of the all-ff info bytes), ff, then 28 x ff
 * (the controller puts the BCH parity in bytes 4..24).
 */
static inline void un_fill_spare(u8 *spare)
{
	unsigned int i;

	for (i = 0; i < UN_SPARE; i++)
		spare[i] = 0xff;
	for (i = 0; i < UN_SPP; i++) {
		spare[i * UN_SPARE_SECT + 1] = 0xd4;
		spare[i * UN_SPARE_SECT + 2] = 0x40;
	}
}

/*
 * 0x8010cd08 -> 0x80101f94 -> 0x801019e0: program one page (main from
 * main_dma, spare from spare_dma, built by un_fill_spare). Refuses any row
 * outside UserImg before touching the controller.
 */
static inline int un_program_page(struct un_hw *hw, u32 row, u32 main_dma,
				  u32 spare_dma, u32 st_dma)
{
	struct un_ucode u = { 0 };
	int rc;

	if (!un_ui_row(row))
		return UN_E_RANGE;
	rc = un_set_feature(hw, FEAT_PROT, 0);
	if (rc)
		return rc;
	rc = un_set_feature(hw, FEAT_CFG, 9);
	if (rc)
		return rc;
	un_push_load(hw, &u, row);
	un_push(hw, &u, SN_WREN);
	un_push(hw, &u, UO_END);
	un_w(hw, UN_MAIN_HI, 0);
	un_w(hw, UN_MAIN_LO, main_dma);
	un_push(hw, &u, SN_LOAD_X4);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, UO_MAIN_WR);
	un_w(hw, UN_SPARE_HI, 0);
	un_w(hw, UN_SPARE_LO, spare_dma);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, SN_LOAD_RAND_X4);
	un_push(hw, &u, 0x08);
	un_push(hw, &u, 0x00);
	un_push(hw, &u, UO_SPARE_WR);
	un_push(hw, &u, UO_END);
	un_w(hw, UN_CFG0, 0x0100817cu);
	un_w(hw, UN_CFG2, 0x01000004u);
	un_w(hw, UN_STAT_HI, 0);
	un_w(hw, UN_STAT_LO, st_dma);
	un_push(hw, &u, SN_PROG_EXEC);
	un_push(hw, &u, (row >> 16) & 0xff);
	un_push(hw, &u, (row >> 8) & 0xff);
	un_push(hw, &u, row & 0xff);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, SN_GET_FEAT);
	un_push(hw, &u, FEAT_STATUS);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_POLL_PROG);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, UN_ECC_CODE);
	un_w(hw, UN_CFG1, 0x001f33ffu);
	un_w(hw, UN_F8, 0x3a);
	un_w(hw, UN_START, UN_ECC_CODE);
	un_w(hw, UN_START, un_r(hw, UN_START) | 1);
	return un_wait(hw);
}

/*
 * 0x80100fe0: erase one block. Refuses any block outside UserImg before
 * touching the controller. Ends with the stock status check (0x80100bbc).
 */
static inline int un_erase_block(struct un_hw *hw, u32 block, u8 *st)
{
	struct un_ucode u = { 0 };
	u32 row = block << UN_PPB_SHIFT;
	u8 prot;
	int rc;

	*st = 0xff;
	if (block < UN_UI_FIRST || block > UN_UI_LAST || !un_ui_row(row))
		return UN_E_RANGE;
	rc = un_get_feature(hw, FEAT_PROT, &prot);
	if (rc)
		return rc;
	rc = un_set_feature(hw, FEAT_PROT, 0);
	if (rc)
		return rc;
	rc = un_set_feature(hw, FEAT_CFG, 0);
	if (rc)
		return rc;
	un_push(hw, &u, SN_WREN);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, SN_ERASE);
	un_push(hw, &u, (row >> 16) & 0xff);
	un_push(hw, &u, (row >> 8) & 0xff);
	un_push(hw, &u, row & 0xff);
	un_push(hw, &u, UO_END);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_CFG0, 0x8102);
	un_w(hw, UN_CFG1, 0x3000);
	un_w(hw, UN_F8, 0x3a);
	un_w(hw, UN_START, 1);
	un_wait(hw);
	u.n = 0;
	un_push(hw, &u, SN_GET_FEAT);
	un_push(hw, &u, FEAT_STATUS);
	un_push(hw, &u, UO_RXBYTE);
	un_push(hw, &u, UO_POLL);
	un_push(hw, &u, UO_DONE);
	un_intclr(hw);
	un_w(hw, UN_START, 1);
	un_wait(hw);
	return un_status(hw, st);
}

#endif
