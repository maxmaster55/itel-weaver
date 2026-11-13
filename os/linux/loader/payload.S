/* zImage and the two device trees, appended by scripts/build-linux.sh
 * (-I <dir with zImage, it9220-sprd.dtb, it9220-arch.dtb>). */
	.section .payload, "a"
	.balign 8
	.globl zimage_start, zimage_end, dtb_sprd_start, dtb_sprd_end, dtb_arch_start, dtb_arch_end
zimage_start:
	.incbin "zImage"
zimage_end:
	.balign 8
dtb_sprd_start:
	.incbin "it9220-sprd.dtb"
dtb_sprd_end:
	.balign 8
dtb_arch_start:
	.incbin "it9220-arch.dtb"
dtb_arch_end:
	.balign 8
