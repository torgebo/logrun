# The package collection of NixOS 26.11 in one fixed version, for everything the system tests use.
# To update it, change the revision and put the checksum there that Nix then reports.
fetchTarball {
  url = "https://github.com/NixOS/nixpkgs/archive/6aa7b2cef3e53e8098d6f01a7dc8f54b350f4957.tar.gz";
  sha256 = "sha256-HyxoX4B6qSi9OVwY6Pu7vbnonVWqjkEUvfUGelIZ3W8=";
}
