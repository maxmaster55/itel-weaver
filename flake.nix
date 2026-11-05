{
  description = "itel IT9220 (Unisoc UMS9117) custom OS / firmware RE toolkit";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems f;
      pkgsFor = system: import nixpkgs { inherit system; };
    in
    {
      devShells = forAll (system:
        let
          pkgs = pkgsFor system;
          pythonEnv = pkgs.python3.withPackages (ps: with ps; [
            pyusb
            capstone
            unicorn
            construct
            pyelftools
            keystone
            r2pipe
          ]);
        in
        {
          default = pkgs.mkShell {
            name = "itel-os";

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
              gdb-multiarch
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
        });
    };
}
