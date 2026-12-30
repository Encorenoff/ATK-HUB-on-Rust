#!/bin/sh
set -eu

catalog="$(dirname "$0")/../../assets/atk-devices.tsv"
LC_ALL=C awk -F '\t' '
    BEGIN { print "# ATK Hub Rust: local-session access to catalogued HID devices." }
    $0 !~ /^#/ && length($1) == 4 && length($2) == 4 &&
        $1 ~ /^[[:xdigit:]]+$/ && $2 ~ /^[[:xdigit:]]+$/ {
        id = toupper($1 ":" $2)
        if (!seen[id]++) {
            printf "SUBSYSTEM==\"hidraw\", KERNELS==\"000[35]:%s.*\", TAG+=\"uaccess\"\n", id
        }
    }
' "$catalog"
# VXE R1 SE / SE+ USB bootloader
echo 'SUBSYSTEM=="hidraw", KERNELS=="0003:3554:F406.*", TAG+="uaccess"'
