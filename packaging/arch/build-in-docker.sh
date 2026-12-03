#!/usr/bin/env bash
# Builds the pacman package in a throwaway Arch container; output lands in dist-linux/.
# Only git-tracked and new unignored files enter the container, so .env.release stays out.
set -euo pipefail
export MSYS_NO_PATHCONV=1

root="$(cd "$(dirname "$0")/../.." && pwd)"
container="termivex-arch-build-$$"
trap 'docker rm -f "$container" >/dev/null 2>&1 || true' EXIT

docker run -d --name "$container" archlinux:latest sleep infinity >/dev/null

(cd "$root" && git ls-files -coz --exclude-standard | tar --null -T - -cf -) |
  docker exec -i "$container" sh -c 'mkdir -p /build && tar -xf - -C /build'

docker exec -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" "$container" bash -euo pipefail -c '
  pacman-key --init >/dev/null 2>&1
  pacman-key --populate archlinux >/dev/null 2>&1
  cd /build/packaging/arch
  deps=$(bash -c "startdir=\$PWD; source ./PKGBUILD; echo \${depends[*]} \${makedepends[*]}")
  pacman -Syu --noconfirm --needed base-devel $deps
  useradd -m builder
  chown -R builder /build
  su builder -c "cd /build/packaging/arch && CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS makepkg --nodeps --force"
'

mkdir -p "$root/dist-linux"
docker exec "$container" sh -c 'cd /build/packaging/arch && tar -cf - *.pkg.tar.zst' |
  tar -xf - -C "$root/dist-linux"
echo "Built: $(ls "$root"/dist-linux/*.pkg.tar.zst)"
