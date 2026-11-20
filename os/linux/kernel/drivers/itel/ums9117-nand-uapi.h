/* SPDX-License-Identifier: GPL-2.0-only WITH Linux-syscall-note */
/*
 * /dev/userimg: the phone's own UserImg partition on the SPI NAND
 * (ums9117-nand.c, docs/boot-flash-recovery.md). Root only.
 *
 * read(2)/pread(2): the partition as stock reads it (ECC on, bad blocks
 * through the stock remap table), 0x1180000 bytes. The first open does the
 * first hardware access: chip id, then the stock format record (VBM_BOOT)
 * and bad-block map (_MAP) in the top 43 blocks. Until then the driver has
 * not touched the controller.
 *
 * There is no write(2). Program and erase exist only in a kernel built with
 * CONFIG_ITEL_UMS9117_NAND_WRITE, only while the module parameter
 * allow_write is 1, and only for blocks 0x160..0x1eb (UserImg); everything
 * else is refused before the controller is touched.
 */
#ifndef UMS9117_NAND_UAPI_H
#define UMS9117_NAND_UAPI_H

#include <linux/ioctl.h>
#include <linux/types.h>

#define UN_UI_START_BLOCK	0x160
#define UN_UI_NBLOCKS		140		/* 0x160..0x1eb */
#define UN_PAGE_BYTES		2048
#define UN_SPARE_BYTES		64
#define UN_PAGES_PER_BLOCK	64
#define UN_BLOCK_BYTES		(UN_PAGE_BYTES * UN_PAGES_PER_BLOCK)
#define UN_UI_BYTES		(UN_UI_NBLOCKS * UN_BLOCK_BYTES)	/* 0x1180000 */
#define UN_MAX_REMAP		128

struct un_info {
	__u8 mid, did;			/* READ ID */
	__u8 feat_a0, feat_b0, feat_c0;	/* protection, configuration, status */
	__u8 chip_known;		/* id in the stock SPI table */
	__u8 write_built;		/* CONFIG_ITEL_UMS9117_NAND_WRITE */
	__u8 write_allowed;		/* write_built and allow_write = 1 */
	__u32 blocks;			/* from the stock table */
	__s32 boot_block;		/* VBM_BOOT record, -1: not found */
	__u32 boot_page;
	__u32 version;			/* VBM_BOOT version (258) */
	__u32 boot_num;			/* reserved top blocks (43) */
	__u32 map0, map1;		/* _MAP blocks */
	__u32 map_sn;			/* sequence number of the map in use */
	__u32 nparts;
	__u32 ui_start, ui_end, ui_attr;	/* entry id 4 as stored */
	__u32 layout_ok;		/* entry 4 = 0x160..0x1eb, attr 0x100 */
	__u32 nremap;			/* bad -> replacement pairs */
	__u32 ui_remapped;		/* pairs touching 0x160..0x1eb */
	__u16 remap[UN_MAX_REMAP][2];
	/* counters since boot */
	__u64 pages_read;
	__u64 sect_refresh, sect_erased, sect_uncorr;
	__u64 pages_programmed, blocks_erased;
	__s32 last_rc;			/* last controller/chip result */
	__u32 pad;
};

/* one physical page, any block (read only); ecc 0 = raw */
struct un_rawpage {
	__u64 main;			/* user pointer, UN_PAGE_BYTES */
	__u64 spare;			/* user pointer, UN_SPARE_BYTES */
	__u32 block, page, ecc;
	__u16 st[2];			/* controller ECC status per sector */
	__u8 verdict[2];		/* 0 ok, 2 refresh, 3 uncorrectable, 8 erased */
	__u8 pad[2];
	__s32 rc;			/* controller result (0 ok) */
};

/* write builds only: UserImg-relative block (0..139) and page (0..63) */
struct un_erase {
	__u32 ui_block;
	__u32 status;			/* chip status byte after the erase */
};

struct un_program {
	__u64 main;			/* user pointer, UN_PAGE_BYTES */
	__u32 ui_block, page;
};

#define UN_IOC_INFO	_IOR('N', 0x40, struct un_info)
#define UN_IOC_RAWPAGE	_IOWR('N', 0x41, struct un_rawpage)
#define UN_IOC_RESCAN	_IO('N', 0x42)
#define UN_IOC_ERASE	_IOWR('N', 0x50, struct un_erase)
#define UN_IOC_PROGRAM	_IOW('N', 0x51, struct un_program)

#endif
