#!/bin/bash

:

U="cosmwasm"
V="0.16.1"

M="x86_64" # Force Intel arch

A="linux/${M/x86_64/amd64}"
S=${M#x86_64}
S=${S:+-$S}

# Build for size, as Rujira does, so no function exceeds the wasmvm limit of
# 100 locals. At opt-level 3 the scheduler and strategy contracts exceed it.
docker run --platform $A --rm -e CARGO_PROFILE_RELEASE_OPT_LEVEL=s -v "$(pwd)":/code \
--mount type=volume,source="$(basename "$(pwd)")_cache",target=/target \
--mount type=volume,source=registry_cache,target=/usr/local/cargo/registry \
$U/optimizer$S:$V
