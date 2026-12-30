#!/bin/bash
# Uses a random service, never the user vault. Run with the local signing identity.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
signer=${METERNEST_SIGN_IDENTITY:-$(cat "$root/.env.signing")}
[[ $signer =~ ^[[:xdigit:]]{40}$ ]] || exit 1
umask 077
d=$(mktemp -d /private/tmp/mn-verify.XXXXXX)
cd "$d"
export CARGO_TARGET_DIR="$d/target"
svc=MeterNest-Isolated-$(uuidgen)
cleanup() {
  security delete-generic-password -s "$svc" -a master-v1 >/dev/null 2>&1 || true
  if [[ "$d" == /private/tmp/mn-verify.* ]]; then rm -rf "$d"; fi
}
trap cleanup EXIT
mkdir src
cat >Cargo.toml <<'TOML'
[package]
name="probe"
version="0.1.0"
edition="2021"
[dependencies]
zeroize="1"
sha2="0.10"
TOML
cp "$root/app/src/keychain_helper.rs" src/
cat >src/main.rs <<'RS'
mod keychain_helper;
mod error {
  pub type AppError=std::io::Error;
  pub trait Message {fn message(s: &str)->Self;}
  impl Message for AppError {fn message(s:&str)->Self {Self::other(s)}}
}
mod util {
pub fn sha256_hex(input:&[u8])->String {use sha2::{Sha256,Digest};format!("{:x}",Sha256::digest(input))}
}
fn main(){
  let n=env!("BUILD");
  let d=env!("HASH");
  assert!(keychain_helper::read(true,"wrong").is_err());
  if n=="0"{assert!(keychain_helper::read(true,d).is_err());}
  let v=keychain_helper::read(n!="0",d).unwrap();
  let h=util::sha256_hex(v.as_bytes());
  if n=="0"{std::fs::write("fingerprint",&h).unwrap();}
  assert_eq!(std::fs::read_to_string("fingerprint").unwrap(),h);
  println!("PASS build {n}");
}
RS
echo 'use crate::error::Message;' >>src/keychain_helper.rs
sed -e "s/MeterNest Accounts/$svc/" -e 's/com.meternest.desktop/com.meternest.isolated/' -e '/if (!trusted()) return 77;/a\
    SecKeychainSetUserInteractionAllowed(false);
' "$root/keychain-helper/main.m" > isolated.m
grep -q "$svc" isolated.m
h=meternest-keychain-helper
clang -Os -fobjc-arc -mmacosx-version-min=13.0 -Wno-deprecated-declarations -framework Security -framework Foundation -DSIGNER="\"$signer\"" isolated.m -o "$h"
codesign -f --options runtime --timestamp=none --sign "$signer" -i com.meternest.isolated.keychain-helper "$h"
export HASH=$(shasum -a 256 "$h"|cut -d' ' -f1)
for n in 0 1 2 3; do
BUILD=$n cargo build --offline --quiet
cp target/debug/probe next
codesign -f --options runtime --timestamp=none --sign "$signer" -i com.meternest.isolated next
mv next probe
./probe
done
# A caller with a different identifier must be rejected even with the same certificate.
codesign -f --options runtime --timestamp=none --sign "$signer" -i com.meternest.other probe
if ./probe >/dev/null 2>&1; then exit 1; fi
codesign -f -s - -i com.meternest.isolated probe
if ./probe >/dev/null 2>&1; then exit 1; fi
status=0
./"$h" </dev/null || status=$?
test "$status" = 77
echo "PASS caller checks"
