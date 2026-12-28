# Runs in a test system that has access to the internet, and only there. For each program that the
# tests need and the system lacks, it prints one line for each package that has to be installed:
#
#     PROGRAM ADDRESS [SHA256]
#
# The arguments are the names of the programs. Only the package manager knows what is missing.
set -eu

has() {
    case "$1" in
        kernel-64k) [ "$(uname -m)" != aarch64 ] || ! dnf -q list kernel-64k-core >/dev/null 2>&1 ;;
        quota) modprobe -n quota_v2 2>/dev/null || modprobe -n xfs 2>/dev/null && ! is_ext4 ;;
        *) command -v "$1" >/dev/null ;;
    esac
}

is_ext4() {
    [ "$(stat -f -c %T /)" = ext2/ext3 ]
}

debian() {
    package="$1"
    if [ "$1" = quota ]; then
        package="linux-modules-extra-$(uname -r)"
    fi
    apt-get install --print-uris -y -qq --no-install-recommends "$package" |
        sed -n "s/^'\([^']*\)' \([^_]*\)_\([^_]*\)_.*/\1 \2 \3/p" |
        while read -r address name version; do
            # Colons in versions are written as %3a in names of files.
            version="$(echo "$version" | sed 's/%3a/:/')"
            checksum="$(apt-cache show "$name=$version" | sed -n 's/^SHA256: //p' | head -n 1)"
            echo "$1 $address $checksum"
        done
}

red_hat() {
    package="$1"
    case "$1" in
        git) package=git-core ;;
        sqlite3) package=sqlite ;;
        kernel-64k) package=kernel-64k-core ;;
    esac
    # Without the updates, because their addresses disappear with the next update.
    dnf -q download --url --resolve --setopt=install_weak_deps=False --disablerepo='updates*' \
        --arch "$(uname -m)" --arch noarch "$package" | sed -n "s/^\(http.*\)/$1 \1/p"
}

alpine() {
    package="$1"
    if [ "$1" = sqlite3 ]; then
        package=sqlite
    fi
    names="$(apk add --simulate "$package" | sed -n 's/^([ 0-9/]*) [IU][a-z]* \([^ ]*\) .*/\1/p')"
    # shellcheck disable=SC2086 # One word for each name.
    apk fetch --url --simulate $names | sed -n "s/^\(http.*\)/$1 \1/p"
}

suse() {
    package="$1"
    if [ "$1" = git ]; then
        package=git-core
    fi
    base="$(zypper lr -u | awk -F ' *[|] *' '$2 ~ /repo-oss$/ { print $NF }')"
    zypper -n --xmlout install --dry-run --no-recommends --details "$package" |
        sed -n 's/.*<solvable .*type="package".*/&/p' | tr ' ' '\n' |
        sed -n 's/^\(name\|edition\|arch\)="\([^"]*\)".*/\1 \2/p' |
        awk -v program="$1" -v base="${base%/*}" '
            { value[$1] = $2 }
            "name" in value && "edition" in value && "arch" in value {
                file = value["name"] "-" value["edition"] "." value["arch"] ".rpm"
                print program, base "/" value["arch"] "/" file
                delete value
            }'
}

if command -v apt-get >/dev/null; then
    find=debian
    sed -i 's/^Types: .*/Types: deb/' /etc/apt/sources.list.d/*.sources 2>/dev/null || true
    apt-get update -qq -o Acquire::Languages=none >&2
elif command -v dnf >/dev/null; then
    find=red_hat
elif command -v apk >/dev/null; then
    find=alpine
    apk update --quiet
else
    find=suse
    zypper -n --gpg-auto-import-keys refresh >&2
fi
for program in "$@"; do
    if ! has "$program"; then
        "$find" "$program"
    fi
done
