# What the system tests need, in fixed versions. All programs come ready-made from the public cache
# of Nix, and only the image of NixOS is put together here. The tests themselves are not Nix builds,
# because builds may not use the hardware support for virtual machines
# (specs/002-linux-system-tests/research.md, R1).
{ system ? builtins.currentSystem }:
let
  packages = import ./nixpkgs.nix;
  packages_for = system: import packages { inherit system; config = { }; overlays = [ ]; };
  pkgs = packages_for system;
  other_system = if system == "x86_64-linux" then "aarch64-linux" else "x86_64-linux";
  # A program without libraries, for scenarios in a folder that contains nothing else.
  static_busybox = system: pkgs.runCommand "static-busybox" { } ''
    mkdir -p $out/share/static
    cp ${(packages_for system).pkgsStatic.busybox}/bin/busybox $out/share/static/busybox
  '';
  nixos = import "${packages}/nixos/lib/eval-config.nix" {
    system = null; # Given by `hostPlatform`.
    modules = [ ./nixos.nix { nixpkgs.hostPlatform = system; } ];
  };
in
{
  # The same system with the programs that some scenarios need. A running test system changes to it.
  nixos_programs =
    (nixos.extendModules {
      modules = [
        ({ pkgs, ... }: {
          environment.systemPackages = with pkgs; [ git nano sqlite tmux vim zsh ];
          virtualisation.podman.enable = true;
        })
      ];
    }).config.system.build.toplevel;

  # The image of the NixOS test system, in the format of the other images. The usual tool for this,
  # `image/repart.nix`, needs user namespaces, which Ubuntu forbids for the accounts of Nix.
  nixos_image =
    let
      inherit (nixos.config.system) boot build;
      architecture = pkgs.stdenv.hostPlatform.efiArch;
      inherit (nixos.config.systemd) package;
      loader = "${package}/lib/systemd/boot/efi/systemd-boot${architecture}.efi";
      files = pkgs.callPackage "${packages}/nixos/lib/make-ext4-fs.nix" {
        storePaths = [ build.toplevel ];
        volumeLabel = "root";
      };
    in
    pkgs.runCommand "nixos.qcow2"
      { nativeBuildInputs = with pkgs; [ dosfstools e2fsprogs mtools qemu-utils util-linux ]; }
      ''
        truncate -s 128M start
        mkfs.vfat -F 32 start
        mmd -i start ::/EFI ::/EFI/BOOT ::/EFI/Linux
        mcopy -i start ${loader} ::/EFI/BOOT/BOOT${pkgs.lib.toUpper architecture}.EFI
        mcopy -i start ${build.uki}/${boot.loader.ukiFile} ::/EFI/Linux/

        cp --sparse=always ${files} files
        chmod +w files
        resize2fs files 4G

        truncate -s 4300M disk
        printf 'label: gpt\nstart=1MiB, size=128MiB, type=U\nstart=129MiB, size=4GiB, type=L\n' |
          sfdisk disk
        dd if=start of=disk bs=1M seek=1 conv=notrunc,sparse
        dd if=files of=disk bs=1M seek=129 conv=notrunc,sparse
        qemu-img convert -f raw -O qcow2 disk $out
      '';

  # The emulator for all processors. It is large, so it is fetched only for emulated systems.
  emulator = pkgs.symlinkJoin {
    name = "emulator";
    paths = [ pkgs.qemu (static_busybox other_system) ];
  };

  # What builds the program for both architectures, with the same bytes on every computer. `settings`
  # tells Cargo about it. Only headers come from musl and the kernel. Nothing of this gets into the
  # program, because Rust brings its own musl. The other programs check and pack the result.
  program_build =
    let
      compiler = pkgs.llvmPackages.clang-unwrapped;
      version = pkgs.lib.versions.major compiler.version;
      headers = architecture: "${(packages_for "${architecture}-linux").musl.dev}/include";
    in
    pkgs.runCommand "program-build" { } ''
      mkdir -p $out/bin $out/x86_64/usr $out/aarch64/usr
      ln -s ${compiler}/bin/clang ${pkgs.llvmPackages.llvm}/bin/llvm-ar $out/bin/
      ln -s ${pkgs.llvmPackages.llvm}/bin/llvm-readelf $out/bin/readelf
      ln -s ${pkgs.gnutar}/bin/tar ${pkgs.gzip}/bin/gzip $out/bin/
      ln -s ${compiler.lib}/lib/clang/${version} $out/compiler
      ln -s ${headers "x86_64"} $out/x86_64/usr/include
      ln -s ${headers "aarch64"} $out/aarch64/usr/include
      for architecture in x86_64 aarch64; do
        target=''${architecture}_unknown_linux_musl
        upper=$(echo $target | tr a-z A-Z)
        flags="--sysroot=$out/$architecture -resource-dir=$out/compiler"
        # Debug information names the folders of the headers.
        flags="$flags -ffile-prefix-map=$out=program-build"
        cat >>$out/settings <<END
      export CC_$target="$out/bin/clang"
      export AR_$target="$out/bin/llvm-ar"
      export CFLAGS_$target="$flags"
      export CARGO_TARGET_''${upper}_LINKER=rust-lld
      END
      done
    '';

  # What checks scripts and workflows, and talks to GitHub in the tests of the release scripts.
  check_tools = pkgs.buildEnv {
    name = "logrun-check-tools";
    ignoreCollisions = true;
    paths = [ pkgs.actionlint pkgs.gh pkgs.shellcheck pkgs.zizmor ];
  };

  # The runner's own programs, without anything from the developer's computer.
  programs = pkgs.buildEnv {
    name = "logrun-system-tests";
    # Several of them bring the same documentation and icons.
    ignoreCollisions = true;
    paths = [
      pkgs.cacert
      pkgs.curl
      pkgs.gnupatch
      pkgs.nbdkit
      pkgs.openssh
      pkgs.python3
      pkgs.qemu_kvm
      pkgs.xorriso
      (static_busybox system)
    ];
  };
}
