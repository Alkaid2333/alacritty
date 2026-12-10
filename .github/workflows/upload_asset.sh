#!/usr/bin/env bash

set -euo pipefail

gh release upload "$GITHUB_REF_NAME" "$1" --repo "$GITHUB_REPOSITORY" --clobber
