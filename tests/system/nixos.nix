# The NixOS test system. There is no ready-made image of NixOS that starts in a virtual machine, so
# this is an ordinary configuration. `default.nix` turns it into an image.
{ modulesPath, pkgs, ... }:
let
  # Accounts come from the configuration here and not from `cloud-init`. This does the rest of its
  # work: it takes the key and the passwords from the same setup disk at the first start.
  setUp = pkgs.writeText "set-up.py" ''
    import json, os, pathlib, pwd, subprocess

    text = pathlib.Path("/run/setup/user-data").read_text().split("\n", 1)[1]
    for user in json.loads(text)["users"]:
        account = pwd.getpwnam(user["name"])
        folder = pathlib.Path(account.pw_dir, ".ssh")
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        keys = folder / "authorized_keys"
        keys.write_text("\n".join(user["ssh_authorized_keys"]) + "\n")
        for path in (folder, keys):
            os.chown(path, account.pw_uid, account.pw_gid)
        if "plain_text_passwd" in user:
            line = f"{user['name']}:{user['plain_text_passwd']}"
            subprocess.run(["chpasswd"], input=line, text=True, check=True)
  '';
in
{
  imports = [ "${modulesPath}/profiles/qemu-guest.nix" ];

  system.stateVersion = "26.11";
  networking.hostName = "tested";
  services.openssh.enable = true;
  environment.systemPackages = [ pkgs.python3 ];
  users.users.tester.isNormalUser = true;
  users.users.second.isNormalUser = true;

  systemd.services.system-tests-set-up = {
    description = "Takes the key and the passwords from the setup disk";
    wantedBy = [ "multi-user.target" ];
    before = [ "sshd.service" ];
    unitConfig.ConditionPathExists = "/dev/disk/by-label/cidata";
    path = [ pkgs.python3 pkgs.shadow pkgs.util-linux ];
    serviceConfig.Type = "oneshot";
    script = ''
      mkdir -p /run/setup
      mount -o ro /dev/disk/by-label/cidata /run/setup
      python3 ${setUp}
      umount /run/setup
    '';
  };

  boot.loader.grub.enable = false;
  boot.kernelParams = [ "console=ttyS0" ];
  boot.initrd.availableKernelModules = [ "virtio_blk" "virtio_pci" ];
  fileSystems."/" = {
    device = "/dev/disk/by-label/root";
    fsType = "ext4";
  };
}
