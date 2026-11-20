{
  description = "itel IT9220 (Unisoc UMS9117) custom OS / firmware RE toolkit";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  # Rust toolchains as flake inputs (no rustup): the hosted WeaverOS blob must
  # be built with the standard library itself compiled for strict alignment
  # (the stock kernel runs with alignment checking on), which needs a nightly
  # with rust-src and `-Zbuild-std`.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems f;
      pkgsFor = system: import nixpkgs {
        inherit system;
        config.allowUnfree = true;
        overlays = [ rust-overlay.overlays.default ];
      };
    in
    {
      devShells = forAll (system:
        let
          pkgs = pkgsFor system;
          # Nightly pinned by flake.lock (the overlay's newest manifest at lock
          # time), with the library sources and the phone's target. Used by
          # scripts/build-weaveros-host.sh via `-Zbuild-std=core,alloc`.
          rustStrict = pkgs.rust-bin.selectLatestNightlyWith (toolchain:
            toolchain.minimal.override {
              extensions = [ "rust-src" ];
              targets = [ "armv7-linux-androideabi" ];
            });
          pythonEnv = pkgs.python3.withPackages (ps: with ps; [
            pyusb
            capstone
            unicorn
            construct
            pyelftools
            r2pipe
            # REA's ELF provider needs pwntools + pyelftools + unicorn.
            pwntools
          ]);
        in
        {
          # Small shell for building our own kernel and talking to the phone.
          # Kept deliberately light so it builds in seconds (the `re` shell
          # pulls in Ghidra, which is a long build).
          kernel = pkgs.mkShell {
            name = "itel-os-kernel";

            packages = [
              rustStrict
              pkgs.gh               # GitHub CLI (repo create / push); login is interactive
              pkgs.uv               # runs the IDA MCP server (.mcp.json -> .tools/uv)
              pkgs.gcc-arm-embedded
              pkgs.binutils
              pkgs.gnumake
              pkgs.cmake
              pkgs.ninja
              pkgs.qemu
              pkgs.python3
              (pkgs.python3.withPackages (ps: [ ps.pyusb ps.capstone ps.unicorn ]))
              # Flashing the phone from Linux:
              #   bun  -> runs tools/spd-tool-bun (PAC flashing, supports UMS9117)
              #   libusb1 -> for the pyusb based tools
              pkgs.bun
              pkgs.libusb1
              # spd_dump (tools/spreadtrum_flash_upstream) links libusb via
              # pkg-config; it is the Linux flasher that also runs code
              # straight from RAM (no NAND write) on UMS9117.
              pkgs.pkg-config
              # Simulator file viewers and media decoders (pinned here).
              pkgs.ffmpeg-headless
              pkgs.poppler-utils
              pkgs.libarchive
              pkgs.dosfstools
              pkgs.exfatprogs
            ];

            shellHook = ''
              echo "itel IT9220 kernel build environment"
              echo "  arm-none-eabi-gcc : $(arm-none-eabi-gcc --version 2>/dev/null | head -1)"
              echo "  rust (strict)     : $(rustc --version 2>/dev/null)"
              echo "  build             : cd src/kernel && make"
              echo "  package           : make package  (DHTB + PAC)"
            '';
          };

          # Linux for the phone (scripts/build-linux.sh, docs/linux.md): armhf
          # cross gcc + static glibc for the kernel, t9keys and the GUI's
          # linker, arm-none-eabi for the loader/launcher, and kbuild's tools.
          # CROSS=armv7l-unknown-linux-gnueabihf- is exported.
          linux =
            let armhf = pkgs.pkgsCross.armv7l-hf-multiplatform;
            in pkgs.mkShell {
              name = "itel-linux";
              packages = [
                armhf.buildPackages.gcc
                pkgs.gcc-arm-embedded
                pkgs.flex pkgs.bison pkgs.bc pkgs.dtc pkgs.cpio pkgs.perl
                pkgs.gnumake pkgs.python3 pkgs.binutils pkgs.dpkg
              ];
              CROSS = "armv7l-unknown-linux-gnueabihf-";
              # -static needs libc.a, which is a separate output
              NIX_LDFLAGS_FOR_TARGET = "-L${armhf.glibc.static}/lib";
              shellHook = ''
                export NIX_LDFLAGS_armv7l_unknown_linux_gnueabihf="-L${armhf.glibc.static}/lib $NIX_LDFLAGS_armv7l_unknown_linux_gnueabihf"
                echo "itel Linux build: CROSS=$CROSS  ($(''${CROSS}gcc -dumpversion))"
              '';
            };

          # Full reverse-engineering toolkit.
          re = pkgs.mkShell {
            name = "itel-os";

            # REA discovers Ghidra and its pwntools-backed ELF provider
            # through these two variables.
            GHIDRA_INSTALL_DIR = "${pkgs.ghidra}/lib/ghidra";
            REA_PWNTOOLS_PYTHON = "${pythonEnv}/bin/python3";

            packages = with pkgs; [
              # --- firmware forensics / unpacking ---
              binwalk
              p7zip
              p7zip-rar
              unzip
              file
              xxd
              hexedit

              # --- disassembly / decompilation ---
              ghidra            # headless-capable: analyzeHeadless
              retdec            # decompiler -> C / LLVM IR
              radare2
              rizin

              # --- emulation & debugging ---
              unicorn
              capstone
              qemu_full         # qemu-system-arm + gdb stub
              gdb               # nixpkgs gdb is multi-target
              openocd           # JTAG/SWD, if we ever get a test rig

              # --- building our own code ---
              gcc-arm-embedded
              cmake
              ninja
              pkg-config
              rustc
              cargo
              rustfmt
              clippy
              llvmPackages.lld  # rust-lld for bare-metal linking

              # --- device / flashing ---
              android-tools     # adb, fastboot
              pythonEnv

              # --- general ---
              git
              curl
              wget
              gnumake

              # REA's MCP server is an npm package; nodejs_22 satisfies its
              # >=22.19 requirement.
              nodejs_22
            ];

            shellHook = ''
              echo "itel IT9220 / Unisoc UMS9117 toolkit ready"
              echo "  ghidra    : $(command -v analyzeHeadless 2>/dev/null || echo 'run via ghidra/ support/analyzeHeadless')"
              echo "  retdec    : $(command -v retdec-decompiler 2>/dev/null || echo n/a)"
              echo "  r2        : $(command -v r2 2>/dev/null || echo n/a)"
              echo "  binwalk   : $(command -v binwalk 2>/dev/null || echo n/a)"
              echo "  arm-gcc   : $(command -v arm-none-eabi-gcc 2>/dev/null || echo n/a)"
              echo "  adb/fb    : $(command -v adb 2>/dev/null || echo n/a) / $(command -v fastboot 2>/dev/null || echo n/a)"
              echo ""
              echo "Project layout:"
              echo "  firmware/   .pac stock firmware (gitignored)"
              echo "  dump/       flash readback dumps (gitignored)"
              echo "  tools/      third-party flashing / packing tools"
              echo "  src/        our own OS + patch tooling"
              echo "  docs/       device facts, runbooks, findings"
            '';
          };

          default = self.devShells.${system}.re;
        });
    };
}
