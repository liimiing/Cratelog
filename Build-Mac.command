#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
exec /bin/bash ./build.sh --install
