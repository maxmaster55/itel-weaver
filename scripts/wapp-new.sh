#!/usr/bin/env bash
# wapp-new.sh NAME ["Display Name"]: start a phone app from the template in
# os/linux/wapps/src/NAME (crate, manifest id and name set). Then edit
# src/lib.rs and run scripts/wapp-build.sh NAME. See docs/57-phone-agent.md.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
name=${1:?usage: wapp-new.sh NAME [\"Display Name\"]}
[[ $name =~ ^[a-z][a-z0-9_-]{0,31}$ ]] || { echo "NAME: lower-case letters, digits, - and _ (max 32)"; exit 1; }
title=${2:-${name^}}
src=$root/os/linux/wapps/src
[ -e "$src/$name" ] && { echo "$src/$name exists"; exit 1; }
mkdir -p "$src/$name"
cp -r "$src/template/Cargo.toml" "$src/template/src" "$src/$name/"
sed -i "s/^name = \"wapp-template\"/name = \"wapp-$name\"/" "$src/$name/Cargo.toml"
sed -i "s/\"id\":\"template\",\"name\":\"Template\",\"short\":\"TMPL\"/\"id\":\"$name\",\"name\":\"$title\",\"short\":\"${name:0:4}\"/" "$src/$name/src/lib.rs"
echo "-> $src/$name (edit src/lib.rs, then scripts/wapp-build.sh $name)"
