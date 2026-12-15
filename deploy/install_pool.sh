#!/usr/bin/env bash
# Sets up a CVN pool of the Rust program on a Linux server: a node that takes
# miners in, counts their work, and records what each of them is owed. It
# starts by itself when the server boots and restarts if it stops.
#
# In short:
#
#   - The pool's blocks pay the miners themselves. Only parts too small for
#     a block go to the pool's own address. Make that wallet on a computer
#     of your own, write its 24 words down, and give this script the
#     address. The node set up here never holds the key.
#   - What the pool's address holds for miners is paid on by a paying
#     service and a timer. This script writes both and DOES NOT ENABLE THE
#     TIMER. The paying command of this program has not paid on a server
#     yet. Wait until a block of the pool's own is a hundred deep, run the
#     paying service once by hand, read its log, and enable the timer then.
#     The end of this script's output gives the commands.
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
#   CVN_PACKAGE_SHA256=64_HEX_DIGITS bash install_pool.sh ...
#
# The package must then have exactly that sum, or nothing is unpacked.
#
# Run as root:
#
#   bash install_pool.sh devnet TAG CVN_POOL_ADDRESS BITCOIN_HEIGHT HOST,HOST,...
#                                         the development network. It has no
#                                         seeds of its own and must be given
#                                         the machines' addresses, and the
#                                         Bitcoin block it starts from. Every
#                                         machine must be given the same
#                                         height.
#   bash install_pool.sh cvn_testnet TAG CVN_POOL_ADDRESS
#                                         the CVN Testnet, which has its seeds
#                                         and its first block in the program
#
# The pool's node makes a key for the paying command beside its record,
# pay_port.key in its folder, readable by the pool's user alone. The paying
# service is given it, proves every request with it, and believes no answer
# without the proof made with it. A key file that is there and is a link, is
# not a file, is not the pool user's, or may be read by others stops this
# script before anything is changed. So does a password file of the saved
# key, /root/cvn_pool_keys/NETWORK/password, that is there and is a link,
# is not a file, is not root's, or may be read or written by anyone but
# root.
#
# The paying service runs as a passing user that systemd makes for each run
# (DynamicUser=yes), not as root. systemd reads the saved key, its password
# and pay_port.key where they lie and hands the run copies of them that it
# alone may read (LoadCredential=). That takes systemd 247 or later. On an
# older systemd the paying service runs as root, as before, and the script
# says so in capitals.
#
# The timer, once enabled, pays every five hours unless another number of
# hours is named, from 1 to 24:
#
#   CVN_POOL_PAY_HOURS=2 bash install_pool.sh cvn_testnet TAG CVN_POOL_ADDRESS
#
# A later run that names no number keeps the hours of the timer that is on
# the server, and falls back on five only where there is no timer yet. A
# timer whose schedule is not the one this script writes (OnCalendar=, say,
# written by hand) is kept as it is, not written afresh, and the script
# says so in capitals with the lines of its schedule.
#
# The pool runs as a user of its own, cvnpool. It keeps its chain and its
# record in /var/lib/cvn_pool/devnet_HEIGHT (or
# /var/lib/cvn_pool/cvn_testnet_rust), a folder apart from the Go pool's:
# this program does not read a Go pool's record, so the folder must hold
# none. The saved key and its password stay where the Go installer keeps
# them, /root/cvn_pool_keys/NETWORK: this program reads the Go program's
# saved key.
#
# A pool of the Go program (cvn-pool-NETWORK, and its timer
# cvn-pool-pay-NETWORK.timer) uses the same ports. If it is enabled or
# running, this script says what stopping it leaves behind and asks for the
# word YES on the terminal, before anything is changed; then it is stopped
# and disabled. Its folders, its chain, its record and its service files are
# left as they are. WHAT THE GO POOL STILL OWES ITS MINERS IS NOT CARRIED
# OVER: see to that before running this. Where there is no terminal to ask
# on, say so beforehand:
#
#   CVN_INSTALL_YES=1 bash install_pool.sh ...
#
# If the pool does not come up on the new release and its service file said
# something else before the run, the files the run wrote over are put back
# from their dated copies and the pool is started from them.
#
# Running it again with the same words is safe: the package is checked again,
# what is already in place is kept, and the pool is restarted. A timer that
# has been enabled since stays enabled. Nothing is ever deleted but the
# folder this script makes for the download.
#
# The pool is never restarted under a paying run. Both paying timers, this
# program's and the Go pool's, are stopped first, and the run stops, with
# the pool left running as it was, while either paying service is at work.
# When the pool is up again the timer is started again, if it was enabled
# before; but not where the paying service ran as root before this run and
# now runs as a passing user, a form that has never run on the server. Then
# the timer is left stopped and the script says in capitals to run the
# paying service once by hand first.
#
# To see what it would do without doing any of it, on any machine and without
# being root:
#
#   CVN_INSTALL_DRY_RUN=1 bash install_pool.sh devnet TAG ADDRESS HEIGHT HOST,...
set -euo pipefail
# Patterns such as A-Z mean the same letters whatever language the server
# speaks, and every answer read below is in English.
export LC_ALL=C
# What is unpacked and written can be read by the node's user, whatever root's
# own umask is on this server.
umask 022

NETWORK="${1:-}"
TAG="${2:-}"
ADDRESS="${3:-}"
HEIGHT="${4:-}"
SEEDS="${5:-}"
PAY_HOURS="${CVN_POOL_PAY_HOURS:-}"   # empty: the hours of the timer that is there, or 5
DRY="${CVN_INSTALL_DRY_RUN:-}"
PINNED="${CVN_PACKAGE_SHA256:-}"    # the package's sum, had from somewhere else
REPO=https://github.com/kalashnikovski/cvn_rust
POOL_USER=cvnpool                   # the user the pool's node runs as
KEYS="/root/cvn_pool_keys/$NETWORK" # the saved key and its password: root only

case "$NETWORK" in
  cvn_testnet) NODE_PORTS=18080:18081; PAGE_PORT=18081; WORK_PORT=18083; DBFILE=cvn_testnet.db ;;
  devnet)      NODE_PORTS=28080:28081; PAGE_PORT=28081; WORK_PORT=28083; DBFILE=cvn_devnet.db ;;
  *) echo "Name the network first: bash install_pool.sh devnet TAG CVN_POOL_ADDRESS BITCOIN_HEIGHT HOST,HOST,...  (or cvn_testnet TAG CVN_POOL_ADDRESS)"; exit 1 ;;
esac
# The tag ends up in an address and is the name of a folder: an empty one is
# refused, and so is one that holds anything but letters, digits, dots,
# dashes and underscores, does not begin with v, or has two dots together.
case "$TAG" in
  ''|*[!A-Za-z0-9._-]*|[!v]*|*..*) echo "Give the release's tag second, as GitHub shows it, for example v5.0.0-rc16: letters, digits, dots, dashes and underscores, beginning with v. Got: '$TAG'"; exit 1 ;;
esac
case "$ADDRESS" in
  CVN_*) ;;
  *) echo "Give the pool's address third, exactly as its wallet shows it: CVN_..."; exit 1 ;;
esac
case "${ADDRESS#CVN_}" in
  ''|*[!0-9a-f]*) echo "That is not an address as a wallet shows it: CVN_ followed by digits and the letters a to f. Got: $ADDRESS"; exit 1 ;;
esac
if [ "${#ADDRESS}" -ne 52 ]; then
  echo "That is not an address as a wallet shows it: CVN_ followed by 48 characters. It has ${#ADDRESS} in all. Got: $ADDRESS"; exit 1
fi
# The package's sum, where one is given: 64 digits and letters from a to f.
case "$PINNED" in
  *[!0-9A-Fa-f]*) echo "CVN_PACKAGE_SHA256 is the package's SHA-256: 64 characters, digits and the letters a to f, and nothing else. Got: '$PINNED'"; exit 1 ;;
esac
if [ -n "$PINNED" ] && [ "${#PINNED}" -ne 64 ]; then
  echo "CVN_PACKAGE_SHA256 is the package's SHA-256: 64 characters. This has ${#PINNED}. Got: '$PINNED'"; exit 1
fi
PINNED=$(printf '%s' "$PINNED" | tr 'A-F' 'a-f')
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
    ''|*[!0-9]*|0*) echo "The development network needs the Bitcoin height it starts from, fourth: a whole number, for example 979721. Got: '$HEIGHT'"; exit 1 ;;
  esac
  if [ -z "$SEEDS" ]; then
    echo "The development network has no seeds of its own. Give the machines' addresses fifth: HOST,HOST,..."; exit 1
  fi
  # A new height is a new first block and a new chain, so it has a folder of
  # its own, with a record of its own. Another height's is never touched.
  DATA="/var/lib/cvn_pool/${NETWORK}_$HEIGHT"
else
  if [ -n "$HEIGHT" ] || [ -n "$SEEDS" ]; then
    echo "A Bitcoin height and seeds can only be given for devnet. The CVN Testnet's first block and seeds are fixed in the program."; exit 1
  fi
  # Apart from the Go pool's folder, /var/lib/cvn_pool/cvn_testnet.
  DATA="/var/lib/cvn_pool/${NETWORK}_rust"
fi
case "$PAY_HOURS" in
  '') ;;
  *[!0-9]*|0*|???*) echo "The hours between payments must be a whole number from 1 to 24, for example 5. Got: $PAY_HOURS"; exit 1 ;;
esac
if [ -n "$PAY_HOURS" ] && [ "$PAY_HOURS" -gt 24 ]; then
  echo "The hours between payments must be a whole number from 1 to 24, for example 5: a pool pays what it owes within a day. Got: $PAY_HOURS"; exit 1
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

KIND=POOL    # in the loudest messages
WAIT=8       # seconds the pool is given to come up before it is looked at
UNIT="cvn-pool-$NETWORK-rust"
UNIT_FILE="/etc/systemd/system/$UNIT.service"
PAY_UNIT="cvn-pool-pay-$NETWORK-rust"
PAY_FILE="/etc/systemd/system/$PAY_UNIT.service"
TIMER_FILE="/etc/systemd/system/$PAY_UNIT.timer"
PAY_KEY="$DATA/pay_port.key"   # made by the pool's node; read by the paying command
GO_UNIT="cvn-pool-$NETWORK"
GO_PAY_UNIT="cvn-pool-pay-$NETWORK"

# A timer file that is a link, or is there and is not a file, is not what
# this script leaves, and nothing is read or written through it: the run
# stops here, before anything is changed.
if [ -z "$DRY" ]; then
  if [ -L "$TIMER_FILE" ]; then
    echo "$TIMER_FILE is a link. This script does not make it so. Look at it before running this again. Nothing was changed."; exit 1
  fi
  if [ -e "$TIMER_FILE" ] && [ ! -f "$TIMER_FILE" ]; then
    echo "$TIMER_FILE is there and is not a file. Look at it before running this again. Nothing was changed."; exit 1
  fi
fi
# The hours between payments, where CVN_POOL_PAY_HOURS names none: those of
# the timer that is on the server, so that a run which only brings a newer
# release does not quietly put a pool that pays every two hours back to
# five. They are read only from a timer whose schedule is the one this
# script writes, line for line: OnBootSec=15min and OnUnitActiveSec=Nh, N
# from 1 to 24, and no other line of schedule. The lines of schedule are the
# six that tell a timer when to run (OnActiveSec, OnBootSec, OnStartupSec,
# OnUnitActiveSec, OnUnitInactiveSec, OnCalendar), and only in its [Timer]
# section: an OnFailure= in [Unit], say, is no schedule. Any other schedule
# (OnCalendar=, two lines of hours, more than 24 hours, ...) was written or
# changed by hand, and is not guessed at: that timer is kept as it is. It is
# not written afresh, so no copy of it is kept, and it is stopped and
# started again around the restart as any timer is. TIMER_KEPT says so, and
# SCHEDULE holds its lines of schedule, to be shown.
HOURS_FROM="given in CVN_POOL_PAY_HOURS"
TIMER_KEPT=""
SCHEDULE=""
if [ -z "$PAY_HOURS" ]; then
  PAY_HOURS=5
  HOURS_FROM="no timer is there yet and no number was given, so the usual five"
  if [ -n "$DRY" ]; then
    HOURS_FROM="a trial run does not look for a timer; a real run takes the hours of $TIMER_FILE if it is there"
  elif [ -f "$TIMER_FILE" ]; then
    # Spaces and tabs are spelt out: the awk of older Debian (mawk 1.3.3)
    # knows no [[:space:]].
    SCHEDULE=$(awk '
      { sub(/^[ \t]+/, ""); sub(/[ \t\r]+$/, "") }
      /^\[/ { in_timer = ($0 == "[Timer]"); next }
      in_timer && /^(OnActiveSec|OnBootSec|OnStartupSec|OnUnitActiveSec|OnUnitInactiveSec|OnCalendar)[ \t]*=/ { print }
    ' "$TIMER_FILE")
    WAS=$(printf '%s\n' "$SCHEDULE" | sed -n 's/^OnUnitActiveSec=\([0-9][0-9]*\)h$/\1/p')
    case "$WAS" in
      ''|*[!0-9]*|0*|???*) WAS="" ;;
    esac
    if [ -n "$WAS" ] && [ "$WAS" -gt 24 ]; then
      WAS=""
    fi
    if [ -n "$WAS" ] && [ "$SCHEDULE" = "$(printf 'OnBootSec=15min\nOnUnitActiveSec=%sh' "$WAS")" ]; then
      PAY_HOURS="$WAS"
      HOURS_FROM="as the timer on this server had it"
    else
      TIMER_KEPT=yes
      PAY_HOURS=""
      HOURS_FROM="the timer on this server was written or changed by hand, and is kept as it is"
    fi
  fi
fi
# How often the timer pays, in the words of this script's last lines.
if [ -n "$TIMER_KEPT" ]; then
  PAY_EVERY="on the schedule of $TIMER_FILE, which was written by hand and which this script did not change"
else
  PAY_EVERY="every $PAY_HOURS hours"
fi

# The program the service runs until now, read from its file before anything
# is changed, wherever that program is and however its folder was named: the
# release before. This run says what it replaced.
RAN_BEFORE=""
if [ -z "$DRY" ] && [ -f "$UNIT_FILE" ]; then
  RAN_BEFORE=$(sed -n '/^ExecStart=/{s/^ExecStart=\([^[:space:]]*\).*/\1/p;q}' "$UNIT_FILE")
fi

# Whether a unit is at work. A service that runs once and ends, as a paying
# service does, is "activating" all the while it runs and never "active";
# both count, and so does one on its way down.
busy() {
  case "$(systemctl is-active "$1" 2>/dev/null || true)" in
    active|activating|deactivating|reloading) return 0 ;;
    *) return 1 ;;
  esac
}
# Whether a unit is enabled: systemctl is-enabled prints exactly "enabled".
# Its --quiet form also succeeds for "static" (a unit with no [Install]
# section, which no enable or disable reaches), "enabled-runtime", "alias"
# and others, none of which is an owner's word that the unit is to be on.
is_enabled() {
  [ "$(systemctl is-enabled "$1" 2>/dev/null || true)" = enabled ]
}
# Whether a paying service is at work, the Go pool's or this program's.
# PAYING names it.
PAYING=""
paying_now() {
  local unit
  for unit in "$GO_PAY_UNIT" "$PAY_UNIT"; do
    if busy "$unit.service"; then
      PAYING="$unit"
      return 0
    fi
  done
  return 1
}
# Stops a paying timer that is running, for the length of this run, and
# notes whether its owner had enabled it. Stopping a timer does not stop a
# paying run it has already begun.
TIMER_HELD=""
TIMER_ENABLED=""
GO_TIMER_HELD=""
GO_TIMER_ENABLED=""
# Set below where the paying service on the server was run as root before
# this run (its file has no DynamicUser=yes) and this run writes it to run
# as a passing user: the new form has never run here, and the timer is not
# started again on it (pay_form_untried).
PAY_FORM_NEW=""
# Why this run left this program's timer stopped, where it did, for the
# last lines: "nokey" (the pool's key for its paying command did not come),
# "failed" (it could not be started again), "untried" (the paying service
# is in a form that has never run here).
TIMER_LEFT_STOPPED=""
hold_timers() {
  if busy "$PAY_UNIT.timer"; then
    if is_enabled "$PAY_UNIT.timer"; then
      TIMER_ENABLED=yes
    fi
    systemctl stop "$PAY_UNIT.timer"
    TIMER_HELD=yes
    echo "   Stopped the paying timer $PAY_UNIT.timer until the pool has been restarted."
  fi
  if busy "$GO_PAY_UNIT.timer"; then
    if is_enabled "$GO_PAY_UNIT.timer"; then
      GO_TIMER_ENABLED=yes
    fi
    systemctl stop "$GO_PAY_UNIT.timer"
    GO_TIMER_HELD=yes
    echo "   Stopped the Go pool's paying timer $GO_PAY_UNIT.timer."
  fi
}
# Starts a timer this run stopped, if its owner had enabled it: this script
# never turns on a timer its owner has not. $1 is the timer, $2 whether this
# run stopped it, $3 whether it was enabled.
release_timer() {
  if [ -z "$2" ]; then
    return 0
  fi
  if [ -z "$3" ]; then
    echo "== THE PAYING TIMER $1 WAS RUNNING BUT NOT ENABLED. THIS RUN STOPPED IT AND IT IS LEFT STOPPED:"
    echo "   this script starts no timer that its owner has not enabled. Nothing is paid by itself until it"
    echo "   is started. If that is what you want:  systemctl enable --now $1"
  elif systemctl start "$1"; then
    echo "   The paying timer $1 is running again, as it was before this run."
  else
    echo "== THE PAYING TIMER $1 COULD NOT BE STARTED AGAIN. Nothing is paid by itself until it is:"
    echo "   systemctl start $1"
    if [ "$1" = "$PAY_UNIT.timer" ]; then
      TIMER_LEFT_STOPPED=failed
    fi
  fi
}
# Whether the paying service now on the server is the passing form, written
# by this run over one that ran as root: a form that has never run here. A
# run that put the earlier files back has the root form in place again.
pay_form_untried() {
  [ -n "$PAY_FORM_NEW" ] && grep -qx 'DynamicUser=yes' "$PAY_FILE" 2>/dev/null
}
# Every timer this run still holds. It is called when the pool is up again,
# and again as the script ends, however it ends: a run that stops half-way
# does not leave a pool without its timer. This program's timer is not
# started again on a paying service in a form that has never run here: a
# passing user that systemd cannot set up (no mount rights, no ACLs, a
# missing key) ends every run with an error and pays nothing, and nobody
# would see it. It is left stopped, and its owner is told to run the
# service once by hand first.
release_timers() {
  if [ -n "$TIMER_HELD" ] && [ -n "$TIMER_ENABLED" ] && pay_form_untried; then
    echo "== THE PAYING TIMER $PAY_UNIT.timer IS LEFT STOPPED. THE PAYING SERVICE NOW RUNS AS A PASSING USER,"
    echo "   AND HAS NEVER RUN THAT WAY ON THIS SERVER: $PAY_FILE ran as root before this run (it had no"
    echo "   DynamicUser=yes). RUN THE PAYING SERVICE ONCE BY HAND AND READ ITS LOG BEFORE THE TIMER IS STARTED AGAIN:"
    echo "     systemctl start $PAY_UNIT; journalctl -u $PAY_UNIT -n 30 --no-pager"
    echo "   Only if that reads well:  systemctl start $PAY_UNIT.timer"
    echo "   The timer is still enabled, so it starts by itself when the server next boots. To keep it off until"
    echo "   then:  systemctl disable $PAY_UNIT.timer   (and afterwards:  systemctl enable --now $PAY_UNIT.timer)"
    TIMER_HELD=""
    TIMER_LEFT_STOPPED=untried
  fi
  release_timer "$PAY_UNIT.timer" "$TIMER_HELD" "$TIMER_ENABLED"
  TIMER_HELD=""
  release_timer "$GO_PAY_UNIT.timer" "$GO_TIMER_HELD" "$GO_TIMER_ENABLED"
  GO_TIMER_HELD=""
}
# Whether a unit is enabled or running.
unit_on() {
  is_enabled "$1" || systemctl is-active --quiet "$1" 2>/dev/null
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
# A service or timer file that is there is copied aside, with the date in its
# name, before it is written afresh. systemd reads only names that end in
# .service or .timer, so it never reads a copy. Once the file is written, a
# copy of one that has not changed is removed again; the others stay, and
# REPLACED names the files they are copies of.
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
# Backs out of a run that has written its service files and restarted
# nothing yet: the files are put back, and a service this run enabled is
# disabled again.
back_out() {
  put_back
  systemctl daemon-reload
  if [ -z "$UNIT_WAS_ENABLED" ]; then
    systemctl disable "$UNIT" >/dev/null 2>&1 || true
  fi
}
# The folder the download is put in. It, and a copy made a moment before of
# a file that did not change, are the only things this script deletes.
TMP=""
tidy() {
  if [ -n "$TMP" ] && [ -d "$TMP" ]; then
    rm -rf "$TMP"
  fi
  release_timers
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

# A paying run that is under way is never cut off, the Go pool's or this
# program's: it may be half-way through sending coins. This first look saves
# the download; the ones that count come just before the pool is restarted.
if [ -n "$DRY" ]; then
  echo "WOULD STOP, with nothing changed, if a paying service ($GO_PAY_UNIT or $PAY_UNIT) is at work at this moment"
elif paying_now; then
  echo "The paying service $PAYING is at work at this moment. Not changing anything."
  echo "Wait until it has ended (journalctl -u $PAYING -n 30 --no-pager) and run this again."; exit 1
fi

# Moving off a Go pool leaves behind what it owes its miners. That is said
# first, and its owner says YES, before anything on the server is changed.
# This script is often pasted into a terminal, and what it would read from
# its own input there is the rest of the paste, so the answer is read from
# the terminal itself. CVN_INSTALL_YES=1 is the answer given beforehand, for
# a run that has no terminal.
GO_POOL_AGREED=""
if [ -n "$DRY" ]; then
  echo "WOULD ASK, if the Go pool $GO_UNIT is enabled or running: for the word YES on the terminal, after saying what stopping it leaves behind."
  echo "WOULD NOT ASK with CVN_INSTALL_YES=1. WOULD STOP, with nothing changed, at any other answer or where there is no terminal."
elif unit_on "$GO_UNIT"; then
  echo "== A POOL OF THE GO PROGRAM IS ON THIS SERVER: $GO_UNIT is enabled or running."
  echo "   It uses the same ports, so this run will stop and disable it, and its paying timer $GO_PAY_UNIT.timer."
  echo "   WHAT THAT LEAVES BEHIND:"
  echo "   - What the Go pool still owes its miners. This program does not read a Go pool's record, so none"
  echo "     of it is carried over, and with its timer disabled the Go pool pays nothing more by itself."
  echo "     If anything is owed, see to it before going on."
  echo "   - Its folder, its chain, its record and its service files. They stay where they are; nothing is deleted."
  echo "   To go back afterwards:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT $GO_PAY_UNIT.timer"
  if [ "${CVN_INSTALL_YES:-}" = 1 ]; then
    echo "   CVN_INSTALL_YES=1 was given: going on without asking."
  elif ! { : < /dev/tty; } 2>/dev/null; then
    echo "There is no terminal to ask on. To go on all the same, run this again with CVN_INSTALL_YES=1 before it."
    echo "Nothing was changed."; exit 1
  else
    printf '   Type YES to go on. Anything else stops here, with nothing changed: ' > /dev/tty
    ANSWER=""
    read -r ANSWER < /dev/tty || true
    if [ "$ANSWER" != YES ]; then
      echo "That was not YES. Nothing was changed."; exit 1
    fi
  fi
  GO_POOL_AGREED=yes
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
# pool goes on running meanwhile: if the package cannot be fetched, or its sum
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
    # program, and never overwritten: a pool may be running from it.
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
  # The program stays root's: the pool's user can run it and never change it.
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
# A server set up by the Go installer has the page in /opt/cvn_node. The node
# reads the file at every call.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if $PROG_DIR/explorer.html is missing and /opt/cvn_node/explorer.html is there: install -m 644 /opt/cvn_node/explorer.html $PROG_DIR/explorer.html"
  echo "WOULD SAY, if both are missing: the pool's front page will show one line."
elif [ -f "$PROG_DIR/explorer.html" ]; then
  echo "   $PROG_DIR/explorer.html is there."
elif [ -f /opt/cvn_node/explorer.html ] && [ ! -L /opt/cvn_node/explorer.html ]; then
  install -m 644 /opt/cvn_node/explorer.html "$PROG_DIR/explorer.html"
  echo "   Copied from /opt/cvn_node/explorer.html."
else
  echo "   THE EXPLORER'S PAGE IS MISSING. This package does not hold explorer.html and there is none in /opt/cvn_node."
  echo "   The pool works without it, but its front page will show one line: its height, and that the page"
  echo "   is not beside the program. Put the file at $PROG_DIR/explorer.html whenever you like; no restart is needed."
fi

echo "== Making the pool's user and folders"
# The node that listens to miners runs as a user of its own, which can read
# neither root's files nor the saved key.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if there is no user $POOL_USER: useradd --system --user-group --home-dir /var/lib/cvn_pool --shell /usr/sbin/nologin $POOL_USER"
elif ! id -u "$POOL_USER" >/dev/null 2>&1; then
  useradd --system --user-group --home-dir /var/lib/cvn_pool --shell /usr/sbin/nologin "$POOL_USER"
fi
# A folder that turns out to be a link to somewhere else is not what this
# script leaves, and nothing is done through it.
# An existing folder is never emptied. A chain and a record already in it
# are kept, and the pool goes on from them. The folder is not the Go pool's,
# so a record in it is this program's own.
# The pool's node keeps the key its paying command proves every message with
# in $PAY_KEY, and makes it when it starts if it is not there. Whoever can read
# it can answer the paying command as the pool's node, so one that is there
# must be a file of the pool's user's own, which nobody else may read or write.
if [ -n "$DRY" ]; then
  echo "WOULD STOP if /var/lib/cvn_pool, $DATA, /root/cvn_pool_keys or $KEYS is a link to somewhere else, or is there and is not a folder"
  echo "WOULD STOP if $PAY_KEY is there and is a link, is not a file, is not $POOL_USER's, or may be read or written by anyone but its owner"
  echo "WOULD STOP if $KEYS/password is there and is a link, is not a file, is not root's, or may be read or written by anyone but root"
  echo "WOULD SAY, if $DATA holds a chain ($DBFILE) or a pool's record (pool_$NETWORK.db) already: it is left as it is."
else
  for path in /var/lib/cvn_pool "$DATA" /root/cvn_pool_keys "$KEYS"; do
    if [ -L "$path" ]; then
      echo "$path is a link to somewhere else. This script does not make it so. Look at it before running this again."; exit 1
    fi
    if [ -e "$path" ] && [ ! -d "$path" ]; then
      echo "$path is there and is not a folder. Look at it before running this again."; exit 1
    fi
  done
  if [ -L "$PAY_KEY" ]; then
    echo "$PAY_KEY is a link. The pool's key for its paying command must be a file of its own."
    echo "Look at it before running this again; taken away, the pool makes a new key when it starts."; exit 1
  fi
  if [ -e "$PAY_KEY" ]; then
    if [ ! -f "$PAY_KEY" ]; then
      echo "$PAY_KEY is there and is not a file. Look at it before running this again."; exit 1
    fi
    KEY_OWNER=$(stat -c '%U' "$PAY_KEY")
    KEY_MODE=$(stat -c '%a' "$PAY_KEY")
    if [ "$KEY_OWNER" != "$POOL_USER" ]; then
      echo "$PAY_KEY is $KEY_OWNER's, not the pool user's ($POOL_USER). This script does not make it so."
      echo "Look at it before running this again; taken away, the pool makes a new key when it starts."; exit 1
    fi
    if [ $(( 8#$KEY_MODE & 8#077 )) -ne 0 ]; then
      echo "$PAY_KEY may be read or written by others than $POOL_USER (its permissions are $KEY_MODE)."
      echo "Whoever can read it can answer the paying command as the pool's node. Make it its owner's alone"
      echo "and run this again:  chmod 600 $PAY_KEY"; exit 1
    fi
  fi
  # The password of the saved key, where it is saved already, is held the
  # same way: a file of root's own that nobody else may read or write.
  # systemd hands the paying service a copy of it, and the paying command
  # sees only the copy's permissions, never those of the file it was made
  # from; so they are looked at here.
  if [ -L "$KEYS/password" ]; then
    echo "$KEYS/password is a link. The password of the pool's saved key must be a file of its own."
    echo "Look at it before running this again."; exit 1
  fi
  if [ -e "$KEYS/password" ]; then
    if [ ! -f "$KEYS/password" ]; then
      echo "$KEYS/password is there and is not a file. Look at it before running this again."; exit 1
    fi
    PASSWORD_OWNER=$(stat -c '%U' "$KEYS/password")
    PASSWORD_MODE=$(stat -c '%a' "$KEYS/password")
    if [ "$PASSWORD_OWNER" != root ]; then
      echo "$KEYS/password is $PASSWORD_OWNER's, not root's. It opens the pool's saved key. This script does not make it so."
      echo "Look at it, and make it root's, before running this again:  chown root:root $KEYS/password"; exit 1
    fi
    if [ $(( 8#$PASSWORD_MODE & 8#077 )) -ne 0 ]; then
      echo "$KEYS/password may be read or written by others than root (its permissions are $PASSWORD_MODE)."
      echo "It opens the pool's saved key. Make it root's alone and run this again:  chmod 600 $KEYS/password"; exit 1
    fi
  fi
  if [ -f "$DATA/$DBFILE" ]; then
    echo "   $DATA already holds a chain ($DBFILE). It is left as it is and the pool goes on from it."
  fi
  if [ -f "$DATA/pool_$NETWORK.db" ]; then
    echo "   $DATA already holds a pool's record (pool_$NETWORK.db). It is left as it is."
    echo "   If it is a Go pool's, put there by hand, this program will refuse it and say so in its log."
  fi
fi
# The folder that holds every network's folder is root's where this script
# makes it, as the seed's is, so that the pool of one network can never make
# or replace the folder of another. One that is there already is left as it
# is, owner and permissions: a Go pool's folder may lie in it, and earlier
# runs of this script gave it to the pool's user. Only the network's own
# folder is the pool's user's.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if /var/lib/cvn_pool is not there: install -d -o root -g root -m 755 /var/lib/cvn_pool"
  echo "WOULD SAY, if it is there: whose it is and its permissions, and that it is left as it is"
elif [ ! -d /var/lib/cvn_pool ]; then
  install -d -o root -g root -m 755 /var/lib/cvn_pool
else
  echo "   /var/lib/cvn_pool is there and is left as it is (owner, group and permissions: $(stat -c '%U:%G %a' /var/lib/cvn_pool))."
fi
run install -d -o "$POOL_USER" -g "$POOL_USER" -m 750 "$DATA"
run install -d -o root -g root -m 700 /root/cvn_pool_keys "$KEYS"

echo "== The firewall: ports $NODE_PORTS for the network, $WORK_PORT for miners"
# This script never turns a firewall on and never adds a rule for remote
# login. It cannot know which port its owner logs in by (sudo does not hand
# on SSH_CONNECTION), and a firewall turned on with the wrong port allowed
# locks him out and cuts off whatever else the server does. Where ufw is on
# already, the node's ports are added to it. Where it is not, the rules it
# would need are printed and the run goes on.
# The port the paying command uses is not opened: it answers on this
# machine only.
if [ -n "$DRY" ]; then
  echo "WOULD LOOK: ufw status"
  echo "WOULD RUN, if ufw is installed and turned on: ufw allow $NODE_PORTS/tcp; ufw allow $WORK_PORT/tcp"
  echo "WOULD SAY, if ufw is missing or not turned on: the rules it would need, and go on."
  echo "NEVER RUN: ufw enable, or ufw allow for remote login."
else
  FIREWALL=""
  if command -v ufw >/dev/null 2>&1; then
    FIREWALL=$(ufw status 2>/dev/null || true)
  fi
  case "$FIREWALL" in
    "Status: active"*)
      ufw allow "$NODE_PORTS"/tcp >/dev/null
      ufw allow "$WORK_PORT"/tcp >/dev/null
      echo "   ufw is on. $NODE_PORTS/tcp and $WORK_PORT/tcp are allowed in it." ;;
    *)
      echo "   UFW IS NOT TURNED ON on this server, or is not installed. This script does not turn it on,"
      echo "   and has added no rule. If you turn it on yourself, allow your own remote login first"
      echo "   (port 22 unless you have moved it), or it will lock you out:"
      echo "     ufw allow YOUR_LOGIN_PORT/tcp"
      echo "     ufw allow $NODE_PORTS/tcp"
      echo "     ufw allow $WORK_PORT/tcp"
      echo "     ufw enable"
      echo "   If the server has another firewall, or its host keeps one in front of it, open $NODE_PORTS/tcp and $WORK_PORT/tcp there." ;;
  esac
fi

echo "== Holding the paying timers until the pool has been restarted"
# Restarting the pool under a paying run would cut the run off between a
# payment prepared and a payment sent. So from here on no paying run may
# begin by itself: both timers are stopped. The run does not go on while a
# paying service is at work, and looks again once the timers are stopped,
# for a run that began in the moment between.
if [ -n "$DRY" ]; then
  echo "WOULD STOP, with no service changed, if a paying service ($GO_PAY_UNIT or $PAY_UNIT) is at work"
  echo "WOULD RUN, for each of $PAY_UNIT.timer and $GO_PAY_UNIT.timer that is running: systemctl stop IT"
  echo "WOULD LOOK AGAIN, and stop the same way if a paying run began in between (starting again each timer that was enabled)"
else
  for look in first second; do
    if paying_now; then
      echo "The paying service $PAYING is at work at this moment. The pool is not restarted under it."
      echo "No service was changed: the pool runs as it did, and release $TAG is unpacked and ready."
      echo "Wait until the paying has ended (journalctl -u $PAYING -n 30 --no-pager) and run this again."; exit 1
    fi
    if [ "$look" = first ]; then
      hold_timers
    fi
  done
fi

echo "== Installing the pool's service"
ARGS="--network $NETWORK --pool $ADDRESS"
if [ -n "$SEEDS" ]; then
  ARGS="$ARGS --seeds $SEEDS"
fi
# A service file of this name that says something else is copied aside before
# it is replaced.
if [ -n "$DRY" ]; then
  echo "WOULD KEEP a copy of each service and timer file below that is there and says something else, beside it: NAME.before-DATE-TIME-NUMBER"
fi
keep_copy "$UNIT_FILE"
# The node listens to strangers. It may write in its own folder and nowhere
# else, and can never become another user.
#
# UMask=0077: what the node makes is its own user's alone, the key it keeps
# for the paying command ($PAY_KEY) among it.
#
# MemoryMax stops a fault from taking the whole server down. What a pool
# uses has not been measured. A seed is held to 800M and stood at about
# 276 MB; a pool is that node with miners' work to check and a record to
# keep, and it does not mine. 2G is two and a half times the seed's limit:
# room enough that a pool at work is not stopped by it, and still an end to
# a fault. Read MemoryCurrent after some hours and set it nearer.
#
# The lines from CapabilityBoundingSet on take from the node what it never
# uses, so that a fault in it reaches less:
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
Description=Covenant Standard (CVN) pool, $NETWORK, Rust
After=network-online.target
Wants=network-online.target

[Service]
User=$POOL_USER
Group=$POOL_USER
WorkingDirectory=$DATA
UMask=0077
ExecStart=$PROG $ARGS
EOF
  if [ "$NETWORK" = devnet ]; then
    echo "Environment=CVN_DEVNET_ANCHOR_HEIGHT=$HEIGHT"
  fi
  cat <<EOF
Restart=always
RestartSec=10
MemoryMax=2G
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

echo "== Writing the paying service and its timer. This run does not enable the timer."
if [ -n "$TIMER_KEPT" ]; then
  echo "== THE PAYING TIMER ON THIS SERVER, $TIMER_FILE, WAS WRITTEN OR CHANGED BY HAND AND IS KEPT AS IT IS."
  echo "   Its hours cannot be read as this script writes them (OnBootSec=15min and OnUnitActiveSec=5h, with a"
  echo "   whole number from 1 to 24, and no other line of schedule in [Timer]). Its schedule, as it stands:"
  if [ -n "$SCHEDULE" ]; then
    printf '%s\n' "$SCHEDULE" | sed 's/^/     /'
  else
    echo "     (no line of schedule in its [Timer] section: OnActiveSec, OnBootSec, OnStartupSec, OnUnitActiveSec,"
    echo "     OnUnitInactiveSec or OnCalendar)"
  fi
  echo "   This run does not write it afresh. It is stopped and started again around the restart, as any timer is."
  echo "   To have this script write it afresh, name the hours:  CVN_POOL_PAY_HOURS=N bash install_pool.sh ..."
else
  echo "   Every $PAY_HOURS hours: $HOURS_FROM."
fi
if [ -n "$DRY" ] && [ -z "${CVN_POOL_PAY_HOURS:-}" ]; then
  echo "WOULD STOP, before anything is changed, if $TIMER_FILE is a link, or is there and is not a file"
  echo "WOULD KEEP $TIMER_FILE as it is, write no timer and keep no copy of it, and SAY SO IN CAPITALS with its lines"
  echo "   of schedule, if the schedule in its [Timer] section is not OnBootSec=15min and OnUnitActiveSec=Nh (N from 1 to 24)"
  echo "   and no other (the lines of schedule: OnActiveSec, OnBootSec, OnStartupSec, OnUnitActiveSec, OnUnitInactiveSec, OnCalendar)"
elif [ -n "$DRY" ]; then
  echo "WOULD STOP, before anything is changed, if $TIMER_FILE is a link, or is there and is not a file"
fi
# Nothing is tried until the pool's key has been saved on this server and
# its password put beside it: the two ConditionPathExists lines.
# The paying command proves every request to the pool's node with the key the
# node keeps beside its record ($PAY_KEY), and believes no answer without the
# proof made with it. No ConditionPathExists is written for it: a run
# skipped by a condition says nothing in the log, and a missing key must be
# seen. What is seen differs by form. In the root form the command runs,
# signs nothing, and says why in its log. In the passing form systemd
# itself cannot hand the run a file that is not there (LoadCredential=), and
# fails the unit before the command starts: the log shows the unit failed
# with status=243/CREDENTIALS, and nothing from the command.
# On the development network the paying command is told the Bitcoin height
# too, so that the network it reckons with is the pool's own in every part.
#
# TimeoutStartSec=30min, in either form. A service that runs once and ends
# is given no time limit by systemd unless it is told one, and a run that
# never ends holds every later run of the timer back, and every later run
# of this script ("at work"). pay_port.key is read as root (by systemd in
# the passing form, by the command in the root form) in the pool's folder,
# which the pool's user can write in: a pipe put there in its place would
# have the reading wait for ever. A paying run talks to the pool's node on
# this server; half an hour is far more than one needs, and a run that
# hangs ends.
#
# The paying command holds the pool's key while it runs. From systemd 247 on
# it runs as a passing user that systemd makes for each run and takes away
# after it (DynamicUser=yes), never as root. The saved key and its password
# stay in $KEYS, root's alone, and the pool's key for its port stays in the
# pool's folder, the pool user's alone. systemd, which is root, reads the
# three as the run begins and hands copies to the passing user, readable by
# it alone, in a folder of their own that is gone when the run ends
# (LoadCredential=; the command finds it in CREDENTIALS_DIRECTORY and reads
# wallet_key.json, password and pay_port.key there). The passing user can
# then be held to far less than root could:
#   - It may write nowhere on the server (ProtectSystem=strict), and /root
#     and /home are hidden from it (ProtectHome=true). It starts in /.
#   - It has none of root's powers (CapabilityBoundingSet= , empty).
#   - It has a /tmp of its own, sees no device but /dev/null and its like,
#     cannot change the kernel's settings, load a module or read the
#     kernel's log, and nothing it starts can gain a power it has not.
#   - MemoryMax=1G. It reads an answer of at most 32 MiB from the pool,
#     unlocks one key and signs; a gigabyte is far more than that, so the
#     limit cannot stop a paying run half-way, and a fault still ends.
# A systemd older than 247 knows no LoadCredential=. There the paying
# command runs as root, as it did before, and this run says so in capitals:
# it may write in the key's folder, where it is started, and nowhere else
# (ReadWritePaths), /root and /home are read-only to it, and root's own
# powers are not taken from it (without them root reads only files that are
# root's own, and whose the key files are on a server set up by hand cannot
# be seen from here).
# Which systemd this is, is asked of the systemd that is running, which is
# the one that will run the paying service: systemctl show --property=Version
# --value ("252.22-1~deb12u1"). The systemctl program on disk may be newer,
# after an upgrade that has not been followed by a reboot. Where the running
# one does not answer with a number first (no systemd running here, say), it
# is read from the first line of systemctl --version ("systemd 252
# (252.22-1~deb12u1)"). One whose number cannot be read either way is taken
# for an older one.
PAY_AS=passing
if [ -n "$DRY" ]; then
  echo "WOULD LOOK: systemctl show --property=Version --value, the number it begins with; where there is none, systemctl --version, the number on its first line"
  echo "WOULD WRITE, with systemd 247 or later: the paying service below, run as a passing user and handed its files by systemd"
  echo "WOULD WRITE, with an older systemd or one whose number cannot be read: the paying service run as root, as before"
  echo "   (--password-file $KEYS/password --pay-key-file $PAY_KEY, WorkingDirectory=$KEYS, ReadWritePaths=$KEYS,"
  echo "   ProtectHome=read-only), and SAY SO IN CAPITALS"
else
  SYSTEMD_SAYS=$(systemctl show --property=Version --value 2>/dev/null | sed -n '1p' || true)
  SYSTEMD_VERSION=$(printf '%s\n' "$SYSTEMD_SAYS" | sed -n 's/^\([0-9][0-9]*\).*/\1/p')
  case "$SYSTEMD_VERSION" in
    ''|*[!0-9]*|0*|??????*) SYSTEMD_VERSION="" ;;
  esac
  SYSTEMD_ASKED="the running systemd (systemctl show --property=Version --value: '$SYSTEMD_SAYS')"
  if [ -z "$SYSTEMD_VERSION" ]; then
    SYSTEMD_ALSO=$(systemctl --version 2>/dev/null | sed -n '1p' || true)
    SYSTEMD_VERSION=$(printf '%s\n' "$SYSTEMD_ALSO" | sed -n 's/^systemd \([0-9][0-9]*\).*/\1/p')
    case "$SYSTEMD_VERSION" in
      ''|*[!0-9]*|0*|??????*) SYSTEMD_VERSION="" ;;
    esac
    SYSTEMD_ASKED="$SYSTEMD_ASKED, nor from the first line of systemctl --version ('$SYSTEMD_ALSO')"
    if [ -n "$SYSTEMD_VERSION" ]; then
      echo "   The running systemd did not give its number ('$SYSTEMD_SAYS'); it is read from systemctl --version instead."
    fi
  fi
  if [ -z "$SYSTEMD_VERSION" ]; then
    PAY_AS=root
    echo "== THE PAYING SERVICE RUNS AS ROOT ON THIS SERVER: the number of this systemd could not be read from"
    echo "   $SYSTEMD_ASKED. systemd hands a service the files it"
    echo "   may read (LoadCredential=) from version 247 on; an older one would not start the paying service"
    echo "   written that way. The paying command holds the pool's key as root, as it did before this script"
    echo "   knew another way. deploy/README.md, \"The paying service\", says what that means."
  elif [ "$SYSTEMD_VERSION" -lt 247 ]; then
    PAY_AS=root
    echo "== THE PAYING SERVICE RUNS AS ROOT ON THIS SERVER: its systemd is version $SYSTEMD_VERSION, and only"
    echo "   version 247 and later hands a service the files it may read (LoadCredential=). The paying command"
    echo "   holds the pool's key as root, as it did before this script knew another way. deploy/README.md,"
    echo "   \"The paying service\", says what that means."
  else
    echo "   systemd $SYSTEMD_VERSION: the paying service runs as a passing user, and systemd hands it its files."
  fi
fi
# A paying service that ran as root before this run (its file has no line
# DynamicUser=yes; any other way of writing it counts as none) and is now
# written to run as a passing user has never run in that form here. Its
# timer, if this run stops it, is not started again: see release_timers.
if [ -n "$DRY" ]; then
  echo "WOULD LEAVE $PAY_UNIT.timer STOPPED, and SAY SO IN CAPITALS with the command to run the paying service once by hand,"
  echo "   if $PAY_FILE is there without the line DynamicUser=yes and the new one runs as a passing user"
elif [ "$PAY_AS" = passing ] && [ -f "$PAY_FILE" ] && ! grep -qx 'DynamicUser=yes' "$PAY_FILE"; then
  PAY_FORM_NEW=yes
fi
# Both files are copied aside first, as the pool's service file is: a paying
# service or a timer changed by hand is not lost.
keep_copy "$PAY_FILE"
if [ -z "$TIMER_KEPT" ]; then
  keep_copy "$TIMER_FILE"
fi
{
  cat <<EOF
[Unit]
Description=Covenant Standard (CVN) pool, $NETWORK, Rust: pay what is owed
After=$UNIT.service
ConditionPathExists=$KEYS/wallet_key.json
ConditionPathExists=$KEYS/password

[Service]
Type=oneshot
TimeoutStartSec=30min
EOF
  if [ "$PAY_AS" = passing ]; then
    cat <<EOF
DynamicUser=yes
LoadCredential=wallet_key.json:$KEYS/wallet_key.json
LoadCredential=password:$KEYS/password
LoadCredential=pay_port.key:$PAY_KEY
WorkingDirectory=/
ExecStart=$PROG --network $NETWORK --pool-pay
EOF
  else
    cat <<EOF
WorkingDirectory=$KEYS
ExecStart=$PROG --network $NETWORK --pool-pay --password-file $KEYS/password --pay-key-file $PAY_KEY
EOF
  fi
  if [ "$NETWORK" = devnet ]; then
    echo "Environment=CVN_DEVNET_ANCHOR_HEIGHT=$HEIGHT"
  fi
  echo "MemoryMax=1G"
  echo "NoNewPrivileges=true"
  echo "ProtectSystem=strict"
  if [ "$PAY_AS" = passing ]; then
    echo "ProtectHome=true"
    echo "CapabilityBoundingSet="
  else
    echo "ReadWritePaths=$KEYS"
    echo "ProtectHome=read-only"
  fi
  cat <<EOF
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
EOF
} | write_file "$PAY_FILE"
copy_kept_or_dropped "$PAY_FILE"
# The hours are counted from the last payment run, and from fifteen minutes
# after the server starts: time for the pool to catch up with the network.
if [ -z "$TIMER_KEPT" ]; then
  write_file "$TIMER_FILE" <<EOF
[Unit]
Description=Covenant Standard (CVN) pool, $NETWORK, Rust: pay what is owed, every $PAY_HOURS hours

[Timer]
OnBootSec=15min
OnUnitActiveSec=${PAY_HOURS}h
AccuracySec=1min

[Install]
WantedBy=timers.target
EOF
  copy_kept_or_dropped "$TIMER_FILE"
fi

# Whether the service was enabled before this run: if the run has to back
# out, a service it enabled is disabled again.
UNIT_WAS_ENABLED=""
if [ -z "$DRY" ] && systemctl is-enabled --quiet "$UNIT" 2>/dev/null; then
  UNIT_WAS_ENABLED=yes
fi
run systemctl daemon-reload
run systemctl enable "$UNIT"
# The last look, with the timers stopped and nothing between it and the
# restart but the stopping of a Go pool, where there is one. Only a paying
# run started by hand can be found here.
if [ -n "$DRY" ]; then
  echo "WOULD LOOK ONCE MORE for a paying service at work, and if there is one: put the service files back, restart nothing, and stop"
elif paying_now; then
  echo "The paying service $PAYING began work while this run was under way. The pool is not restarted under it."
  echo "Backing out:"
  back_out
  echo "The pool was not restarted and runs as it did before this run."
  echo "Wait until the paying has ended (journalctl -u $PAYING -n 30 --no-pager) and run this again."; exit 1
fi

# The Go program's pool uses the same ports, so it goes first: its timer,
# then the pool. Both are stopped and disabled, and nothing of them is
# deleted. The Go pool's record stays in its own folder. Its owner was told
# what that leaves behind, and said YES, when this run began.
GO_POOL_STOPPED=""
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if the Go pool's timer $GO_PAY_UNIT.timer is enabled or running: systemctl disable --now $GO_PAY_UNIT.timer"
  echo "WOULD RUN, if the Go pool $GO_UNIT is enabled or running (and YES was said for it): systemctl disable --now $GO_UNIT"
  echo "WOULD SAY SO for each it did."
else
  if unit_on "$GO_UNIT" && [ -z "$GO_POOL_AGREED" ]; then
    echo "The Go pool, $GO_UNIT, was neither enabled nor running when this run began, and is now."
    echo "It is not stopped without its owner's word. Backing out:"
    back_out
    echo "Nothing was stopped or restarted. Run this again."; exit 1
  fi
  if unit_on "$GO_PAY_UNIT.timer"; then
    systemctl disable --now "$GO_PAY_UNIT.timer"
    echo "== STOPPED AND DISABLED THE GO POOL'S PAYING TIMER, $GO_PAY_UNIT.timer."
  elif [ -n "$GO_TIMER_HELD" ]; then
    echo "== THE GO POOL'S PAYING TIMER, $GO_PAY_UNIT.timer, WAS RUNNING WITHOUT BEING ENABLED. It was stopped and is left stopped."
  fi
  # From here on the Go pool's timer is off on purpose, and is not started
  # again as this run ends.
  GO_TIMER_HELD=""
  if unit_on "$GO_UNIT"; then
    systemctl disable --now "$GO_UNIT"
    GO_POOL_STOPPED=yes
    echo "== STOPPED AND DISABLED THE GO PROGRAM'S POOL, $GO_UNIT: it uses the same ports."
    echo "   Its folder, its chain, its record of what miners are owed and its service files are left as they are."
    echo "   This program does not read that record: what the Go pool still owed is not carried over."
    echo "   To go back:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT $GO_PAY_UNIT.timer"
  fi
fi
run systemctl restart "$UNIT"

if [ -n "$DRY" ]; then
  echo "WOULD RUN: sleep $WAIT; systemctl --no-pager --lines=8 status $UNIT"
  echo "WOULD, if the pool is not running then and its service file said something else before this run: put the files kept in the dated copies back, restart the pool from them, and say so loudly."
  echo "WOULD STOP with a message if the pool is not running then."
else
  sleep "$WAIT"
  echo
  systemctl --no-pager --lines=8 status "$UNIT" || true
  echo
  if ! systemctl is-active --quiet "$UNIT"; then
    echo "THE POOL DID NOT STAY RUNNING ON RELEASE $TAG. The lines above say why; the commonest cause is an"
    echo "address that is not written exactly as the wallet shows it for this network."
    echo "More:  journalctl -u $UNIT -n 50 --no-pager"
    start_again_as_before
    if [ -n "$GO_POOL_STOPPED" ]; then
      echo "   The Go program's pool was stopped and disabled by this run and is NOT started again."
      echo "   To go back to it:  systemctl disable --now $UNIT; systemctl enable --now $GO_UNIT $GO_PAY_UNIT.timer"
    fi
    exit 1
  fi
fi
# The pool makes its key for the paying command as it starts, if it was not
# there. The paying timer is started again only once the key is there: a run
# without it would sign nothing.
if [ -n "$DRY" ]; then
  echo "WOULD WAIT up to 30 seconds for $PAY_KEY, which the pool makes as it starts if it is not there"
  echo "WOULD SAY SO IN CAPITALS, and leave $PAY_UNIT.timer stopped, if it is not there then"
else
  KEY_WAITED=0
  while { [ ! -f "$PAY_KEY" ] || [ -L "$PAY_KEY" ]; } && [ "$KEY_WAITED" -lt 30 ]; do
    sleep 1
    KEY_WAITED=$((KEY_WAITED + 1))
  done
  if [ -f "$PAY_KEY" ] && [ ! -L "$PAY_KEY" ]; then
    echo "   The pool's key for its paying command is there: $PAY_KEY"
  else
    echo "== THE POOL HAS NOT MADE ITS KEY FOR THE PAYING COMMAND, $PAY_KEY, WITHIN 30 SECONDS."
    echo "   The paying command signs nothing without it. The pool's log says why:"
    echo "     journalctl -u $UNIT -n 50 --no-pager"
    if [ -n "$TIMER_HELD" ]; then
      echo "   The paying timer $PAY_UNIT.timer, which this run stopped, is LEFT STOPPED. Once the key is there:"
      echo "     systemctl start $PAY_UNIT.timer"
      TIMER_HELD=""
      TIMER_LEFT_STOPPED=nokey
    fi
  fi
fi
# The timer is as its owner left it: off after a first run, and on again
# now if it was enabled and this run stopped it, unless the paying service
# is now in a form that has never run here.
if [ -n "$DRY" ]; then
  echo "WOULD RUN, if $PAY_UNIT.timer was enabled and this run stopped it: systemctl start $PAY_UNIT.timer"
  echo "WOULD SAY SO IN CAPITALS, and start nothing, if it was running without being enabled,"
  echo "   or if the paying service ran as root before this run and now runs as a passing user."
else
  release_timers
fi
echo
if [ -n "$DRY" ]; then
  echo "The trial run ends here. Nothing was changed. A real run would end by saying:"
  echo
fi
echo "Done. The pool for $NETWORK is running release $TAG of the Rust program and will start by itself after a reboot."
if [ "$NETWORK" = devnet ]; then
  echo "  It starts from Bitcoin block $HEIGHT. Every other machine must be given the same height."
fi
echo "  Its blocks pay:         the miners themselves; parts too small for a block go to"
echo "                          $ADDRESS"
echo "  Miners connect to:      this server, port $WORK_PORT"
echo "  Its chain and record:   $DATA (it runs as the user $POOL_USER, not as root)"
echo "  Copies of its record:   $DATA/backups, one an hour. Fetch them to another machine:"
echo "                          they do not outlive this server."
echo "  The program:            $PROG"
if [ -n "$DRY" ]; then
  echo "  Its key for paying:     $PAY_KEY (a real run says here whether it is there)"
elif [ -f "$PAY_KEY" ] && [ ! -L "$PAY_KEY" ]; then
  echo "  Its key for paying:     $PAY_KEY, there, $POOL_USER's alone"
else
  echo "  ITS KEY FOR PAYING IS NOT THERE: $PAY_KEY. The paying command signs nothing until the pool has made it."
fi
echo "                          The paying service, by the timer or by hand, proves every request with it,"
echo "                          and refuses any answer that is not the pool's own node's: a program that"
echo "                          took the pool's port while the pool was down is given nothing signed."
if [ -n "$RAN_BEFORE" ] && [ "$RAN_BEFORE" != "$PROG" ]; then
  echo "  It replaced:            $RAN_BEFORE (left where it is)"
fi
echo "Look at it now:"
echo "  journalctl -u $UNIT -n 30 --no-pager"
echo "  systemctl show $UNIT -p MemoryCurrent      (read it again after some hours; the limit is 2G)"
echo "  curl -m 10 http://127.0.0.1:$PAGE_PORT/tip"
echo "  curl -m 10 http://127.0.0.1:$PAGE_PORT/pool"
echo "  (For the first seconds, while the pool is catching up, its page may say this node is not a pool.)"
echo
if [ -n "$DRY" ]; then
  echo "THE PAYING TIMER: a real run says here whether it is off, on, or enabled and not running, and whether the saved key is there."
  TIMER_ON=""
  TIMER_ENABLED_NOW=""
  KEY_THERE=""
else
  # The timer is on only if it is enabled and running, and this run did
  # not leave it stopped: an enabled timer that is not running pays nothing
  # until it is started or the server boots.
  TIMER_ON=""
  TIMER_ENABLED_NOW=""
  if is_enabled "$PAY_UNIT.timer"; then
    TIMER_ENABLED_NOW=yes
    if [ -z "$TIMER_LEFT_STOPPED" ] && systemctl is-active --quiet "$PAY_UNIT.timer" 2>/dev/null; then
      TIMER_ON=yes
    fi
  fi
  KEY_THERE=""
  if [ -f "$KEYS/wallet_key.json" ] && [ -f "$KEYS/password" ]; then
    KEY_THERE=yes
  fi
fi
if [ -n "$TIMER_ON" ]; then
  echo "THE PAYING TIMER IS ON: it was enabled before this run, is left so, and is running. Payments go out by"
  echo "themselves, $PAY_EVERY. The last run:"
  echo "  journalctl -u $PAY_UNIT -n 30 --no-pager"
else
  if [ -n "$TIMER_ENABLED_NOW" ]; then
    echo "THE PAYING TIMER IS ENABLED AND IS NOT RUNNING. Nothing is paid by itself until it is started, or"
    echo "until the server next boots, when it starts by itself."
    case "$TIMER_LEFT_STOPPED" in
      untried) echo "This run left it stopped: the paying service now runs as a passing user, and has never run that way here." ;;
      nokey)   echo "This run left it stopped: the pool's key for its paying command, $PAY_KEY, did not come." ;;
      failed)  echo "This run stopped it and could not start it again: the lines above say so." ;;
      *)       echo "This run did not leave it so; systemctl status $PAY_UNIT.timer says more." ;;
    esac
    if pay_form_untried; then
      echo "RUN THE PAYING SERVICE ONCE BY HAND AND READ ITS LOG BEFORE THE TIMER IS STARTED AGAIN."
    fi
  else
    if [ -n "$TIMER_KEPT" ]; then
      echo "THE PAYING TIMER IS KEPT AS IT WAS, AND IS NOT ENABLED. Nothing is paid by itself yet."
    else
      echo "THE PAYING TIMER IS WRITTEN AND NOT ENABLED. Nothing is paid by itself yet."
    fi
    echo "The paying command of this program has not paid on a server before. Leave the timer off until"
    echo "the pool has found a block and that block is a hundred deep: until then there is nothing it"
    echo "could pay, and nothing to judge a first run by."
  fi
  if [ -z "$KEY_THERE" ]; then
    echo
    echo "The pool's key is not saved on this server yet (or the trial run did not look). The paying"
    echo "service does nothing without it. Once, as root:"
    echo "  1. Save the pool's key, locked with a password of at least 8 characters. In the wallet"
    echo "     choose 6 (Recovery words and saved key), then c:"
    echo "       cd $KEYS && $PROG --network $NETWORK --wallet"
    echo "  2. Put that password in a file only root can read (it is not shown as you type):"
    echo "       ( umask 077; read -rsp 'Password: ' p; echo; printf '%s\n' \"\$p\" > $KEYS/password )"
  fi
  echo
  if [ -n "$TIMER_ENABLED_NOW" ]; then
    echo "Run the paying service once by hand and read what it says:"
    echo "  systemctl start $PAY_UNIT; journalctl -u $PAY_UNIT -n 30 --no-pager"
    echo "Only if that reads well, start the timer again; it pays $PAY_EVERY:"
    echo "  systemctl start $PAY_UNIT.timer"
  else
    echo "Then, when a block of the pool's own is a hundred deep, run the paying service once by hand"
    echo "and read what it says:"
    echo "  systemctl start $PAY_UNIT; journalctl -u $PAY_UNIT -n 30 --no-pager"
    echo "Only if that reads well, let it pay by itself, $PAY_EVERY:"
    echo "  systemctl enable --now $PAY_UNIT.timer"
  fi
fi
