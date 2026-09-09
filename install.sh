#!/usr/bin/env bash
# Builds BDR-1 in release mode and installs the CLAP/VST3 bundles into the
# user's plugin folders.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"

CLAP_DIR="${HOME}/.clap"
VST3_DIR="${HOME}/.vst3"

echo "Building BDR-1 (release)..."
cargo run --package xtask --release -- bundle bdr-1 --release

BUNDLE_DIR="target/bundled"

mkdir -p "${CLAP_DIR}" "${VST3_DIR}"

echo "Installing CLAP plugin to ${CLAP_DIR}"
cp -r "${BUNDLE_DIR}/bdr-1.clap" "${CLAP_DIR}/"

echo "Installing VST3 plugin to ${VST3_DIR}"
rm -rf "${VST3_DIR}/bdr-1.vst3"
cp -r "${BUNDLE_DIR}/bdr-1.vst3" "${VST3_DIR}/"

echo "Done. BDR-1 is installed for CLAP and VST3 hosts."
