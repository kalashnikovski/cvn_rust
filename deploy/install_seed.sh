#!/usr/bin/env bash
# Sets up a CVN seed node of the Rust program on a Linux server, as a service
# that starts by itself when the server boots and restarts if it stops.
#
# A seed keeps the chain, checks every block and passes blocks on. It does
# not mine, so it needs no wallet.
#
# The program is not built here. A release's package is fetched from GitHub
# and its SHA-256 sum is checked against the release's own list. If the sum
# does not say OK for the package, nothing is unpacked and nothing is changed.
#
# That list comes from the same place as the package. It shows that the
# download was not damaged, and no more: whoever could put another package
# there could put another list beside it. No release is signed with a key of
# the project's. To hold the package to a sum you have from somewhere else,
# give it (deploy/README.md says where to get one):
#
#   CVN_PACKAGE_SHA256=64_HEX_DIGITS bash install_seed.sh ...
#
# The package must then have exactly that sum, or nothing is unpacked.
#
# Run as root, once for each network the server should serve:
#
#   bash install_seed.sh devnet TAG BITCOIN_HEIGHT HOST,HOST,...
#                                         the development network. It has no
#                                         seeds of its own and must be given
#                                         the machines' addresses, and the
#                                         Bitcoin block it starts from. Every
#                                         machine must be given the same
#                                         height.
#   bash install_seed.sh cvn_testnet TAG  the CVN Testnet, which has its seeds
#                                         and its first block in the program
#
# For example:
#
#   bash install_seed.sh devnet v5.0.0-rc16 979721 207.148.67.11,64.177.44.185
#
# The seed runs as a user of its own, cvn-seed. It keeps its chain in
# /var/lib/cvn_seed/devnet_HEIGHT (or /var/lib/cvn_seed/cvn_testnet_rust),
# a folder apart from the Go program's. The program is unpacked under
# /opt/cvn_rust/TAG, for example /opt/cvn_rust/v5.0.0-rc16.
#
# A seed of the Go program (cvn-seed-NETWORK) uses the same ports. If one is
# enabled or at work, this script says so in its first lines, before the
# download and before anything is changed, and stops and disables it just
# before the new seed is started. It looks again before the service file is
# written, and stops with no service changed if the answer is not the same. Its folders, its chain and its service
# file are left as they are. To keep a Go seed running, and have the run
# stop with nothing changed if there is one:
#
#   CVN_KEEP_GO_SEED=1 bash install_seed.sh ...
#
# Running it again with the same words is safe: the package is checked again,
# what is already in place is kept, and the seed is restarted. Nothing is
# ever deleted but the folder this script makes for the download.
#
# To see what it would do without doing any of it, on any machine and without
# being root:
#
#   CVN_INSTALL_DRY_RUN=1 bash install_seed.sh devnet TAG HEIGHT HOST,HOST,...
set -euo pipefail
# Patterns such as A-Z mean the same letters whatever language the server
# speaks, and every answer read below is in English.
export LC_ALL=C
# What is unpacked and written can be read by the node's user, whatever root's
# own umask is on this server.
umask 022

NETWORK="${1:-}"
TAG="${2:-}"
HEIGHT="${3:-}"
SEEDS="${4:-}"
DRY="${CVN_INSTALL_DRY_RUN:-}"
PINNED="${CVN_PACKAGE_SHA256:-}"    # the package's sum, had from somewhere else
KEEP_GO="${CVN_KEEP_GO_SEED:-}"     # 1: stop, with nothing changed, if a Go seed is there
REPO=https://github.com/kalashnikovski/cvn_rust
SEED_USER=cvn-seed                 # the user the seed's node runs as
GO_DIR=/opt/cvn_node               # the Go program's folder: read, never changed

case "$NETWORK" in
  cvn_testnet) PORTS=18080:18081; PAGE_PORT=18081; DBFILE=cvn_testnet.db ;;
  devnet)      PORTS=28080:28081; PAGE_PORT=28081; DBFILE=cvn_devnet.db ;;
  *) echo "Name the network first: bash install_seed.sh devnet TAG BITCOIN_HEIGHT HOST,HOST,...  (or cvn_testnet TAG)"; exit 1 ;;
esac
# The tag ends up in an address and is the name of a folder: an empty one is
# refused, and so is one that holds anything but letters, digits, dots,
# dashes and underscores, does not begin with v, or has two dots together.
case "$TAG" in
  ''|*[!A-Za-z0-9._-]*|[!v]*|*..*) echo "Give the release's tag second, as GitHub shows it, for example v5.0.0-rc16: letters, digits, dots, dashes and underscores, beginning with v. Got: '$TAG'"; exit 1 ;;
esac
# The package's sum, where one is given: 64 digits and letters from a to f.
case "$PINNED" in
  *[!0-9A-Fa-f]*) echo "CVN_PACKAGE_SHA256 is the package's SHA-256: 64 characters, digits and the letters a to f, and nothing else. Got: '$PINNED'"; exit 1 ;;
esac
if [ -n "$PINNED" ] && [ "${#PINNED}" -ne 64 ]; then
  echo "CVN_PACKAGE_SHA256 is the package's SHA-256: 64 characters. This has ${#PINNED}. Got: '$PINNED'"; exit 1
fi
PINNED=$(printf '%s' "$PINNED" | tr 'A-F' 'a-f')
# A word that is not 1 is not taken for 1, nor passed over: either would
# do what its owner did not mean to a Go seed.
case "$KEEP_GO" in
  ''|1) ;;
  *) echo "CVN_KEEP_GO_SEED is 1, to keep a seed of the Go program running and stop with nothing changed if there is one, or not set. Got: '$KEEP_GO'"; exit 1 ;;
esac
# The seeds end up in a service file written by root: nothing but addresses
# and the commas between them is let through. No port numbers, and no IPv6
# address written with colons: the program does not read an address that has
# a colon in it. An address that begins with a dash would be read as an
# option of the program, so there is none.
case "$SEEDS" in
  *[!A-Za-z0-9.,-]*) echo "Give the machines' addresses alone, with commas between them and nothing else: HOST,HOST,..."; exit 1 ;;
esac
case ",$SEEDS" in
  *,-*) echo "An address cannot begin with a dash. Give the machines' addresses alone, with commas between them: HOST,HOST,..."; exit 1 ;;
esac
if [ "$NETWORK" = devnet ]; then
  case "$HEIGHT" in
    ''|*[!0-9]*|0*) echo "The development network needs the Bitcoin height it starts from, third: a whole number, for example 979721. Got: '$HEIGHT'"; exit 1 ;;
  esac
  if [ -z "$SEEDS" ]; then
    echo "The development network has no seeds of its own. Give the machines' addresses fourth: HOST,HOST,..."; exit 1
  fi
  # A new height is a new first block and a new chain, so it has a folder of
  # its own. The chain of another height is never touched.
  DATA="/var/lib/cvn_seed/${NETWORK}_$HEIGHT"
else
  if [ -n "$HEIGHT" ] || [ -n "$SEEDS" ]; then
    echo "A Bitcoin height and seeds can only be given for devnet. The CVN Testnet's first block and seeds are fixed in the program."; exit 1
  fi
  # Apart from the Go seed's folder, /var/lib/cvn_seed/cvn_testnet.
  DATA="/var/lib/cvn_seed/${NETWORK}_rust"
fi
if [ -z "$DRY" ] && [ "$(id -u)" -ne 0 ]; then
  echo "Run this as root (or with sudo)."; exit 1
fi

# The package is named after the kind of processor.
case "$(uname -m)" in
  x86_64|amd64)  ARCH=amd64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) echo "There is no package for this kind of processor: $(uname -m). The packages are for amd64 and arm64."; exit 1 ;;
esac
# A release is kept in a folder of its whole tag's name, so that no two tags
# share one: v5.0.0-rc17 in /opt/cvn_rust/v5.0.0-rc17. The check above has
# left nothing in the tag that a folder's name cannot hold. This script used
# to name the folder after the end of the tag alone (/opt/cvn_rust/rc16, for
# v5.0.0-rc16 and for v5.0.1-rc16 alike). A folder named that way is never
# written to again, and is left as it is.
RELEASE="/opt/cvn_rust/$TAG"
NAMED_BEFORE="/opt/cvn_rust/${TAG##*-}"
case "${TAG##*-}" in
  ''|.|"$TAG") NAMED_BEFORE="" ;;   # no such folder was ever made, or it is the same one
esac
PACKAGE="cvn_rust_linux_$ARCH.tar.gz"
SUMS="SHA256SUMS_linux_$ARCH.txt"
PROG_DIR="$RELEASE/cvn_rust_linux_$ARCH"
PROG="$PROG_DIR/cvn_miner"
FROM="$REPO/releases/download/$TAG"

KIND=SEED    # in the loudest messages
WAIT=5       # seconds the seed is given to come up before it is looked at
UNIT="cvn-seed-$NETWORK-rust"
UNIT_FILE="/etc/systemd/system/$UNIT.service"
GO_UNIT="cvn-seed-$NETWORK"

# The program the service runs until now, read from its file before anything
# is changed, wherever that program is and however its folder was named: the
# release before. This run says what it replaced.
RAN_BEFORE=""
if [ -z "$DRY" ] && [ -f "$UNIT_FILE" ]; then
  RAN_BEFORE=$(sed -n '/^ExecStart=/{s/^ExecStart=\([^[:space:]]*\).*/\1/p;q}' "$UNIT_FILE")
fi

# Whether the Go program's seed is on: enabled, or at work. A seed that is
# starting, or waiting to be started again after it stopped (systemd says
# "activating" for both), or on its way down, counts as at work: it holds,
# or will hold, the same ports.
go_seed_on() {
  if systemctl is-enabled --quiet "$GO_UNIT" 2>/dev/null; then
    return 0
  fi
  case "$(systemctl is-active "$GO_UNIT" 2>/dev/null || true)" in
    active|activating|deactivating|reloading) return 0 ;;
    *) return 1 ;;
  esac
}
# Runs a command. In a trial run it is printed and not run.
run() {
  if [ -n "$DRY" ]; then
    echo "WOULD RUN: $*"
  else
    "$@"
  fi
}
# Writes what it is given to a file. In a trial run the file is printed.
write_file() {
  if [ -n "$DRY" ]; then
    echo "WOULD WRITE $1:"
    echo "----------------------------------------------------------------"
    cat
    echo "----------------------------------------------------------------"
  else
    cat > "$1.new"
    chmod 644 "$1.new"
    mv -f "$1.new" "$1"
  fi
}
# Fetches one file. Nothing but HTTPS is spoken, to GitHub and to wherever it
# sends on to, with TLS 1.2 or newer. A server that does not answer within
# half a minute, or a download that is not done in fifteen, is given up.
fetch() {
  curl -fL --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 --connect-timeout 30 --max-time 900 -o "$1" "$2"
}
# A service file that is there is copied aside, with the date in its name,
# before it is written afresh. systemd reads only names that end in
# .service, so it never reads a copy. Once the file is written, a copy of
# one that has not changed is removed again; another stays, and REPLACED
# names the file it is a copy of.
STAMP="before-$(date +%Y%m%d-%H%M%S)-$$"
REPLACED=()
keep_copy() {
  if [ -z "$DRY" ] && [ -f "$1" ]; then
    cp -p "$1" "$1.$STAMP"
  fi
}
copy_kept_or_dropped() {
  if [ -z "$DRY" ] && [ -f "$1.$STAMP" ]; then
    if cmp -s "$1.$STAMP" "$1"; then
      rm -f "$1.$STAMP"   # the copy this run made a moment ago: the file has not changed
    else
      REPLACED+=("$1")
      echo "   $1 said something else before. The old one is kept as $1.$STAMP"
    fi
  fi
}
# Puts back every file this run wrote over, from its dated copy. What this
# run wrote is kept too, under a name of its own, so that it can be read.
put_back() {
  local file
  if [ "${#REPLACED[@]}" -eq 0 ]; then
    return 0
  fi
  for file in "${REPLACED[@]}"; do
    cp -p "$file" "$file.set-aside-${STAMP#before-}"
    cp -p "$file.$STAMP" "$file.new"
    mv -f "$file.new" "$file"
    echo "   $file is as it was before this run. What this run wrote is kept as $file.set-aside-${STAMP#before-}"
  done
}
# After a start that failed. Where the service file said something else
# before this run, the files kept in the dated copies are put back and the
# service is started from them: a node that ran before this run is not left
# starting over and over on a release that does not start.
start_again_as_before() {
  local file had_another=""
  if [ "${#REPLACED[@]}" -gt 0 ]; then
    for file in "${REPLACED[@]}"; do
      if [ "$file" = "$UNIT_FILE" ]; then
        had_another=yes
      fi
    done
  fi
  echo
  if [ -z "$had_another" ]; then
    echo "== THERE IS NO EARLIER SERVICE FILE TO GO BACK TO: $UNIT_FILE is new, or says what it said before this run."
    echo "   The service is left as it is, and systemd goes on trying to start it every ten seconds."
    echo "   To stop that:  systemctl disable --now $UNIT"
    return 0
  fi
  echo "== PUTTING BACK THE SERVICE FILES THAT WERE THERE BEFORE THIS RUN, AND STARTING THE $KIND FROM THEM."
  put_back
  systemctl daemon-reload
  systemctl restart "$UNIT" || true
  sleep "$WAIT"
  echo
  systemctl --no-pager --lines=8 status "$UNIT" || true
  echo
  if systemctl is-active --quiet "$UNIT"; then
    echo "== THE $KIND RUNS AGAIN AS IT DID BEFORE THIS RUN${RAN_BEFORE:+, FROM $RAN_BEFORE}."
    echo "   RELEASE $TAG IS NOT RUNNING. It stays unpacked in $RELEASE; nothing of it was removed."
  else
    echo "== THE $KIND DOES NOT RUN FROM THE EARLIER SERVICE FILE EITHER. IT IS DOWN."
    echo "   The earlier file is in place and systemd goes on trying. Read:  journalctl -u $UNIT -n 50 --no-pager"
    echo "   (A program of an earlier release may refuse a chain that a later one has written to; its log says.)"
  fi
}
# The folder the download is put in. It, and a copy made a moment before of
# a file that did not change, are the only things this script deletes.
TMP=""
tidy() {
  if [ -n "$TMP" ] && [ -d "$TMP" ]; then
    rm -rf "$TMP"
  fi
}
trap tidy EXIT

if [ -n "$DRY" ]; then
  echo "== A TRIAL RUN: nothing is changed. Every command and every file is printed instead."
  echo "   Where the real run looks at the server first, the trial says what it would look at."
fi

# One run at a time on a server. The lock is held on descriptor 9 until this
# script ends.
if [ -z "$DRY" ] && command -v flock >/dev/null 2>&1; then
  exec 9>/run/cvn_rust_install.lock
  if ! flock -n 9; then
    echo "Another install is running on this server. Not changing anything."; exit 1
  fi
fi

# A seed of the Go program uses the same ports, and is stopped and disabled
# just before the new seed is started. That is said here, before the
# download and before anything is changed, so that its owner hears it while
# he can still stop the run. It is looked at again just before the service
# file is written, and if the answer is not the same, the run stops there
# with no service changed. CVN_KEEP_GO_SEED=1 stops the run here instead,
# with nothing changed.
GO_SEED_ON=""
if [ -n "$DRY" ]; then
  echo "WOULD LOOK whether the Go program's seed $GO_UNIT is enabled or at work (active, activating, deactivating or reloading), and if it is, SAY HERE, before anything is changed:"
  echo "   == A SEED OF THE GO PROGRAM IS ON THIS SERVER: $GO_UNIT. This run will stop and disable it (it uses the same ports); its folder and chain are kept."
  echo "      To go back afterwards:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT"
  if [ -n "$KEEP_GO" ]; then
    echo "WOULD STOP there, with nothing changed: CVN_KEEP_GO_SEED=1 was given."
  fi
elif go_seed_on; then
  GO_SEED_ON=yes
  echo "== A SEED OF THE GO PROGRAM IS ON THIS SERVER: $GO_UNIT. This run will stop and disable it (it uses the same ports); its folder and chain are kept."
  echo "   To go back afterwards:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT"
  if [ -n "$KEEP_GO" ]; then
    echo "CVN_KEEP_GO_SEED=1 was given: the Go seed is left as it is, and this run stops here. Nothing was changed."
    echo "The two cannot run side by side. To go on, run this again without CVN_KEEP_GO_SEED, or stop the Go seed"
    echo "yourself first:  systemctl disable --now $GO_UNIT"; exit 1
  fi
fi

echo "== Installing what this script needs, if it is missing"
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if curl is missing: apt-get update -y; apt-get install -y ca-certificates curl"
elif ! command -v curl >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive
  # What apt starts may stay running after this script has ended. It is not
  # handed the lock (9>&-), or the next run would be told another is running.
  apt-get update -y 9>&-
  apt-get install -y ca-certificates curl 9>&-
fi
if [ -z "$DRY" ]; then
  for tool in curl sha256sum tar systemctl install; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      echo "This server has no '$tool', which this script needs. Not changing anything."; exit 1
    fi
  done
fi

echo "== Getting the package of $TAG and checking it"
# The package is fetched into a folder of its own and checked there. The old
# seed goes on running meanwhile: if the package cannot be fetched, or its sum
# is wrong, this stops here and nothing on the server has changed.
if [ -n "$DRY" ]; then
  echo "WOULD STOP if /opt/cvn_rust or $RELEASE is a link to somewhere else, or is there and is not a folder"
else
  for path in /opt/cvn_rust "$RELEASE"; do
    if [ -L "$path" ]; then
      echo "$path is a link to somewhere else. This script does not make it so. Look at it before running this again. Nothing was changed."; exit 1
    fi
    if [ -e "$path" ] && [ ! -d "$path" ]; then
      echo "$path is there and is not a folder. Look at it before running this again. Nothing was changed."; exit 1
    fi
  done
fi
run install -d -o root -g root -m 755 /opt/cvn_rust "$RELEASE"
if [ -n "$DRY" ]; then
  echo "WOULD RUN: mktemp -d $RELEASE/.getting.XXXXXX     (called TMP below, deleted at the end)"
  echo "WOULD RUN: curl -fL --proto =https --proto-redir =https --tlsv1.2 --retry 3 --connect-timeout 30 --max-time 900 -o TMP/$PACKAGE $FROM/$PACKAGE"
  echo "WOULD RUN: the same for TMP/$SUMS from $FROM/$SUMS"
  if [ -n "$PINNED" ]; then
    echo "WOULD RUN: sha256sum < TMP/$PACKAGE"
    echo "WOULD STOP, with nothing unpacked, unless that is the sum given in CVN_PACKAGE_SHA256: $PINNED"
  fi
  echo "WOULD RUN: (cd TMP && sha256sum -c --ignore-missing $SUMS)"
  echo "WOULD STOP unless that prints exactly: $PACKAGE: OK"
  if [ -z "$PINNED" ]; then
    echo "WOULD SAY: CVN_PACKAGE_SHA256 was not given; the list of sums came from the same place as the package and shows only that the download was not damaged."
  fi
  echo "WOULD RUN: tar -xzf TMP/$PACKAGE -C TMP/unpacked --no-same-owner --no-same-permissions"
  echo "WOULD STOP unless TMP/unpacked/cvn_rust_linux_$ARCH is a folder, and no link, that holds the file cvn_miner"
  echo "WOULD RUN, if $PROG_DIR is not there yet: mv -T TMP/unpacked/cvn_rust_linux_$ARCH $PROG_DIR"
  echo "WOULD STOP if $PROG is there and is not the program of this package"
  echo "WOULD RUN: install -m 644 TMP/$PACKAGE TMP/$SUMS $RELEASE/"
  echo "WOULD SAY, if $UNIT_FILE is there and runs another program than $PROG: which program it replaces, and that it is left where it is"
  if [ -n "$NAMED_BEFORE" ]; then
    echo "WOULD SAY, if $NAMED_BEFORE is there: that it is a folder named the older way, and is left as it is"
  fi
else
  TMP=$(mktemp -d "$RELEASE/.getting.XXXXXX")
  fetch "$TMP/$PACKAGE" "$FROM/$PACKAGE"
  fetch "$TMP/$SUMS" "$FROM/$SUMS"
  HAS=$(sha256sum < "$TMP/$PACKAGE")
  HAS="${HAS%% *}"
  echo "   The SHA-256 of $PACKAGE as it was fetched: $HAS"
  # A sum its owner has from somewhere else comes first: a package that is
  # not the one named is never unpacked, whatever the list beside it says.
  if [ -n "$PINNED" ]; then
    if [ "$HAS" != "$PINNED" ]; then
      echo "THE PACKAGE IS NOT THE ONE NAMED. CVN_PACKAGE_SHA256 gives $PINNED"
      echo "and the package fetched from $FROM has the sum above."
      echo "Nothing was unpacked and nothing was changed."; exit 1
    fi
    echo "   That is the sum given in CVN_PACKAGE_SHA256."
  fi
  # The answer is read in English, whatever language the server speaks.
  CHECKED=$(cd "$TMP" && LC_ALL=C sha256sum -c --ignore-missing "$SUMS" 2>&1) || true
  echo "$CHECKED"
  if ! printf '%s\n' "$CHECKED" | grep -qxF "$PACKAGE: OK"; then
    echo "The sum of $PACKAGE is not the one $SUMS gives for it. Nothing was unpacked and nothing was changed."; exit 1
  fi
  if [ -z "$PINNED" ]; then
    echo "   CVN_PACKAGE_SHA256 WAS NOT GIVEN. The list of sums came from the same place as the package:"
    echo "   the OK above shows that the download was not damaged on the way, and nothing more. Whoever"
    echo "   could put another package there could put another list beside it. To hold the package to a"
    echo "   sum from somewhere else, see deploy/README.md, \"A sum from somewhere else\"."
  fi
  mkdir "$TMP/unpacked"
  # Root unpacks it: no file takes the owner the package names for it, nor
  # permissions wider than this script's umask leaves.
  tar -xzf "$TMP/$PACKAGE" -C "$TMP/unpacked" --no-same-owner --no-same-permissions
  if [ -L "$TMP/unpacked/cvn_rust_linux_$ARCH" ] || [ ! -d "$TMP/unpacked/cvn_rust_linux_$ARCH" ]; then
    echo "The package does not hold a folder cvn_rust_linux_$ARCH (a link by that name is not one). Nothing was changed."; exit 1
  fi
  if [ ! -f "$TMP/unpacked/cvn_rust_linux_$ARCH/cvn_miner" ] || [ -L "$TMP/unpacked/cvn_rust_linux_$ARCH/cvn_miner" ]; then
    echo "The package does not hold cvn_rust_linux_$ARCH/cvn_miner. Nothing was changed."; exit 1
  fi
  if [ -e "$PROG_DIR" ] || [ -L "$PROG_DIR" ]; then
    # Unpacked by an earlier run, or by hand. It is kept if it is the same
    # program, and never overwritten: a seed may be running from it.
    if [ -L "$PROG_DIR" ] || [ ! -f "$PROG" ] || [ -L "$PROG" ]; then
      echo "$PROG_DIR is there and does not hold the program as a package does. Look at it before running this again. Nothing was changed."; exit 1
    fi
    HAVE=$(sha256sum < "$PROG")
    WANT=$(sha256sum < "$TMP/unpacked/cvn_rust_linux_$ARCH/cvn_miner")
    if [ "$HAVE" != "$WANT" ]; then
      echo "$PROG is there and is not the program of the package of $TAG. It is left as it is, and nothing was changed."
      echo "Look at it. To unpack afresh, move $PROG_DIR aside yourself and run this again."; exit 1
    fi
    echo "   $PROG is already there and is the program of this package: kept."
  else
    mv -T "$TMP/unpacked/cvn_rust_linux_$ARCH" "$PROG_DIR"
  fi
  # The program stays root's: the seed's user can run it and never change it.
  chown root:root "$PROG_DIR" "$PROG"
  chmod 755 "$PROG_DIR" "$PROG"
  # The package and its list of sums are kept beside it, as a record.
  install -m 644 "$TMP/$PACKAGE" "$TMP/$SUMS" "$RELEASE/"
  if [ -n "$RAN_BEFORE" ] && [ "$RAN_BEFORE" != "$PROG" ]; then
    echo "   The release before: the service runs $RAN_BEFORE until now. That program and its folder are left as they are."
  fi
  if [ -n "$NAMED_BEFORE" ] && [ -d "$NAMED_BEFORE" ]; then
    echo "   $NAMED_BEFORE is there: a folder named the older way, after the end of a tag alone. It is left as it is;"
    echo "   this release is in $RELEASE."
  fi
fi

echo "== Putting the explorer's page beside the program, if it is not there"
# Packages after release candidate 16 hold explorer.html; that one does not.
# A seed set up by the Go installer has the page in /opt/cvn_node. The node
# reads the file at every call.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if $PROG_DIR/explorer.html is missing and $GO_DIR/explorer.html is there: install -m 644 $GO_DIR/explorer.html $PROG_DIR/explorer.html"
  echo "WOULD SAY, if both are missing: the seed's front page will show one line."
elif [ -f "$PROG_DIR/explorer.html" ]; then
  echo "   $PROG_DIR/explorer.html is there."
elif [ -f "$GO_DIR/explorer.html" ] && [ ! -L "$GO_DIR/explorer.html" ]; then
  install -m 644 "$GO_DIR/explorer.html" "$PROG_DIR/explorer.html"
  echo "   Copied from $GO_DIR/explorer.html."
else
  echo "   THE EXPLORER'S PAGE IS MISSING. This package does not hold explorer.html and there is none in $GO_DIR."
  echo "   The seed works without it, but its front page will show one line: its height, and that the page"
  echo "   is not beside the program. Put the file at $PROG_DIR/explorer.html whenever you like; no restart is needed."
fi

echo "== Making the seed's user and folder"
# The node listens to strangers, so it runs as a user of its own, with a
# folder of its own to write in. It cannot change the program.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if there is no user $SEED_USER: useradd --system --user-group --home-dir /var/lib/cvn_seed --shell /usr/sbin/nologin $SEED_USER"
elif ! id -u "$SEED_USER" >/dev/null 2>&1; then
  useradd --system --user-group --home-dir /var/lib/cvn_seed --shell /usr/sbin/nologin "$SEED_USER"
fi
# The folder that holds every network's folder is root's, so that the seed of
# one network can never make or replace the folder of another. A folder that
# turns out to be a link to somewhere else is not what this script leaves,
# and nothing is done through it.
run install -d -o root -g root -m 755 /var/lib/cvn_seed
# An existing folder is never emptied. A chain already in it is kept, and the
# seed goes on from it.
if [ -n "$DRY" ]; then
  echo "WOULD STOP if $DATA is a link to somewhere else, or is there and is not a folder"
  echo "WOULD SAY, if $DATA holds a chain ($DBFILE) already: it is left as it is and the seed goes on from it."
else
  if [ -L "$DATA" ]; then
    echo "$DATA is a link to somewhere else. This script does not make it so. Look at it before running this again."; exit 1
  fi
  if [ -e "$DATA" ] && [ ! -d "$DATA" ]; then
    echo "$DATA is there and is not a folder. Look at it before running this again."; exit 1
  fi
  if [ -f "$DATA/$DBFILE" ]; then
    echo "   $DATA already holds a chain ($DBFILE). It is left as it is and the seed goes on from it."
  fi
fi
run install -d -o "$SEED_USER" -g "$SEED_USER" -m 750 "$DATA"

echo "== The firewall: the network's ports ($PORTS)"
# This script never turns a firewall on and never adds a rule for remote
# login. It cannot know which port its owner logs in by (sudo does not hand
# on SSH_CONNECTION), and a firewall turned on with the wrong port allowed
# locks him out and cuts off whatever else the server does. Where ufw is on
# already, the node's ports are added to it. Where it is not, the rules it
# would need are printed and the run goes on.
if [ -n "$DRY" ]; then
  echo "WOULD LOOK: ufw status"
  echo "WOULD RUN, if ufw is installed and turned on: ufw allow $PORTS/tcp"
  echo "WOULD SAY, if ufw is missing or not turned on: the rules it would need, and go on."
  echo "NEVER RUN: ufw enable, or ufw allow for remote login."
else
  FIREWALL=""
  if command -v ufw >/dev/null 2>&1; then
    FIREWALL=$(ufw status 2>/dev/null || true)
  fi
  case "$FIREWALL" in
    "Status: active"*)
      ufw allow "$PORTS"/tcp >/dev/null
      echo "   ufw is on. $PORTS/tcp is allowed in it." ;;
    *)
      echo "   UFW IS NOT TURNED ON on this server, or is not installed. This script does not turn it on,"
      echo "   and has added no rule. If you turn it on yourself, allow your own remote login first"
      echo "   (port 22 unless you have moved it), or it will lock you out:"
      echo "     ufw allow YOUR_LOGIN_PORT/tcp"
      echo "     ufw allow $PORTS/tcp"
      echo "     ufw enable"
      echo "   If the server has another firewall, or its host keeps one in front of it, open $PORTS/tcp there." ;;
  esac
fi

# The download may have taken up to fifteen minutes since the Go seed was
# looked at. It is looked at again here, the last moment before anything of
# the services is changed: from here to its stop nothing waits. Where the
# answer is not the one the run began with, the run stops: a Go seed that
# came on meanwhile was not told of, and one that went off was told it would
# be stopped. Nothing of the services has been changed.
if [ -n "$DRY" ]; then
  echo "WOULD LOOK AGAIN whether $GO_UNIT is enabled or at work (active, activating, deactivating or reloading), and STOP,"
  echo "   with no service changed and saying why, if the answer is not the one of the first look"
else
  GO_SEED_NOW=""
  if go_seed_on; then
    GO_SEED_NOW=yes
  fi
  if [ "$GO_SEED_NOW" != "$GO_SEED_ON" ]; then
    if [ -n "$GO_SEED_NOW" ]; then
      echo "THE GO PROGRAM'S SEED, $GO_UNIT, WAS NEITHER ENABLED NOR AT WORK WHEN THIS RUN BEGAN, AND IS NOW."
      echo "It is not stopped without its owner having been told first."
    else
      echo "THE GO PROGRAM'S SEED, $GO_UNIT, WAS ENABLED OR AT WORK WHEN THIS RUN BEGAN, AND IS NEITHER NOW."
      echo "Something else has changed it meanwhile; this run does not go on over it."
    fi
    echo "No service was changed: the seed runs as it did, and release $TAG is unpacked and ready in $RELEASE."
    echo "Run this again; it looks afresh."; exit 1
  fi
fi

echo "== Installing the service"
ARGS="--network $NETWORK --no-mining"
if [ -n "$SEEDS" ]; then
  ARGS="$ARGS --seeds $SEEDS"
fi
# A service file of this name that says something else is copied aside before
# it is replaced.
if [ -n "$DRY" ]; then
  echo "WOULD KEEP a copy of the service file below, if it is there and says something else, beside it: NAME.before-DATE-TIME-NUMBER"
fi
keep_copy "$UNIT_FILE"
# The seed needs little; MemoryMax stops a fault from taking the whole server
# down. The node may write in its own folder and nowhere else, and can never
# become another user.
#
# The lines from CapabilityBoundingSet on take from the node what it never
# uses, so that a fault in it, which listens to strangers, reaches less:
#   - CapabilityBoundingSet= (empty): it runs as a user of its own on ports
#     above 1024 and needs none of root's powers.
#   - RestrictAddressFamilies: it speaks IPv4 and IPv6. AF_NETLINK is how it
#     finds the machine's own address and its router when it asks the router
#     to open a port, and AF_UNIX is what the system's own lookup of names
#     may use; with those two left out it could do neither. Raw packets and
#     every other kind of socket are shut.
#   - PrivateDevices: it opens no device but the ones this still gives
#     (/dev/null, /dev/urandom and their like).
#   - ProtectKernelTunables, ProtectKernelModules, ProtectKernelLogs: it
#     reads /proc and /sys and changes nothing there.
#   - LockPersonality: it never changes the kind of system it runs as.
# MemoryDenyWriteExecute is left out on purpose: the node checks proofs of
# work with code it writes as it runs, and that line would forbid it. A
# systemd too old to know one of these lines says so in its log and goes on.
{
  cat <<EOF
[Unit]
Description=Covenant Standard (CVN) seed node, $NETWORK, Rust
After=network-online.target
Wants=network-online.target

[Service]
User=$SEED_USER
Group=$SEED_USER
WorkingDirectory=$DATA
ExecStart=$PROG $ARGS
EOF
  if [ "$NETWORK" = devnet ]; then
    echo "Environment=CVN_DEVNET_ANCHOR_HEIGHT=$HEIGHT"
  fi
  cat <<EOF
Restart=always
RestartSec=10
MemoryMax=800M
LimitNOFILE=65536
NoNewPrivileges=true
ProtectSystem=strict
ReadWritePaths=$DATA
ProtectHome=true
PrivateTmp=true
CapabilityBoundingSet=
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
LockPersonality=true

[Install]
WantedBy=multi-user.target
EOF
} | write_file "$UNIT_FILE"
copy_kept_or_dropped "$UNIT_FILE"

# The Go program's seed uses the same ports, so it goes first. It is stopped
# and disabled, and nothing of it is deleted. Whether it is there was looked
# at, and said, as this run began, and looked at again before the service
# file was written.
GO_SEED_STOPPED=""
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if the Go program's seed $GO_UNIT was enabled or at work when this run began and still was at the look before: systemctl disable --now $GO_UNIT"
  echo "WOULD SAY SO if it did."
elif [ -n "$GO_SEED_ON" ]; then
  systemctl disable --now "$GO_UNIT"
  GO_SEED_STOPPED=yes
  echo "== STOPPED AND DISABLED THE GO PROGRAM'S SEED, $GO_UNIT: it uses the same ports."
  echo "   Its folder ($GO_DIR), its chain and its service file are left as they are."
  echo "   To go back:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT"
fi
run systemctl daemon-reload
run systemctl enable "$UNIT"
run systemctl restart "$UNIT"

if [ -n "$DRY" ]; then
  echo "WOULD RUN: sleep $WAIT; systemctl --no-pager --lines=8 status $UNIT"
  echo "WOULD, if the seed is not running then and its service file said something else before this run: put the file kept in the dated copy back, restart the seed from it, and say so loudly."
  echo "WOULD STOP with a message if the seed is not running then."
else
  sleep "$WAIT"
  echo
  systemctl --no-pager --lines=8 status "$UNIT" || true
  echo
  if ! systemctl is-active --quiet "$UNIT"; then
    echo "THE SEED DID NOT STAY RUNNING ON RELEASE $TAG. The lines above say why; more:  journalctl -u $UNIT -n 50 --no-pager"
    start_again_as_before
    if [ -n "$GO_SEED_STOPPED" ]; then
      echo "   The Go program's seed was stopped and disabled by this run and is NOT started again."
      echo "   To go back to it:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT"
    fi
    exit 1
  fi
fi
echo
if [ -n "$DRY" ]; then
  echo "The trial run ends here. Nothing was changed. A real run would end by saying:"
  echo
fi
echo "Done. The seed for $NETWORK is running release $TAG of the Rust program and will start by itself after a reboot."
if [ "$NETWORK" = devnet ]; then
  echo "  It starts from Bitcoin block $HEIGHT. Every other machine must be given the same height."
fi
echo "  Its chain and files:    $DATA (it runs as the user $SEED_USER, not as root)"
echo "  The program:            $PROG"
if [ -n "$RAN_BEFORE" ] && [ "$RAN_BEFORE" != "$PROG" ]; then
  echo "  It replaced:            $RAN_BEFORE (left where it is)"
fi
echo "  Stop it:                systemctl stop $UNIT"
echo "Look at it now:"
echo "  journalctl -u $UNIT -n 30 --no-pager"
echo "  systemctl show $UNIT -p MemoryCurrent      (read it again after some minutes; the limit is 800M)"
echo "  curl -m 10 http://127.0.0.1:$PAGE_PORT/tip"
