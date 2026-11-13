/* WeaverOS Linux loader entry. The launcher's hand-off (os/userimg/src/
 * launch_img.s) copies this image to 0x81000000 and jumps to 0x81000200 in
 * ARM state, SVC mode, IRQ/FIQ masked, MMU and caches off, VBAR = 0. */
	.syntax unified
	.arch armv7-a
	.arm
	.section .header, "ax"
	.globl _image_start
_image_start:
	/* DHTB header like every FDL/RAM image: the launcher (launch.c)
	 * refuses to hand over to an image that does not start with it */
	.ascii "DHTB"
	.word	1
	.ascii "WeaverOS Linux loader"
	.balign 0x200, 0
	.globl _start
_start:
	cpsid	aif
	ldr	sp, =0x81000000			/* grows down into the dead stock code area */
	mrc	p15, 0, r0, c1, c0, 0
	orr	r0, r0, #0x1000			/* I-cache on: works without the MMU */
	mcr	p15, 0, r0, c1, c0, 0
	isb
	bl	loader_main
1:	wfi
	b	1b

/* void boot_linux(uint32_t zimage, uint32_t dtb): r0=0, r1=~0, r2=dtb */
	.globl boot_linux
boot_linux:
	mov	r4, r0
	mov	r2, r1
	mrc	p15, 0, r0, c1, c0, 0
	bic	r0, r0, #0x1000			/* I-cache off, as the boot protocol prefers */
	mcr	p15, 0, r0, c1, c0, 0
	mov	r0, #0
	mcr	p15, 0, r0, c7, c5, 0		/* ICIALLU */
	mcr	p15, 0, r0, c7, c5, 6		/* BPIALL */
	dsb
	isb
	mov	r1, #-1				/* no machine number: DT boot */
	bx	r4

/* uint64_t read_cntpct(void) */
	.globl read_cntpct
read_cntpct:
	isb
	mrrc	p15, 0, r0, r1, c14
	bx	lr

/* uint32_t read_cntfrq(void) */
	.globl read_cntfrq
read_cntfrq:
	mrc	p15, 0, r0, c14, c0, 0
	bx	lr

/* uint32_t read_cpsr(void) */
	.globl read_cpsr
read_cpsr:
	mrs	r0, cpsr
	bx	lr

/* uint32_t read_midr(void) */
	.globl read_midr
read_midr:
	mrc	p15, 0, r0, c0, c0, 0
	bx	lr

	.ltorg
