#!/bin/sh
# Turns a fresh Debian or Ubuntu server into a build machine for a Slipway server: one that does
# the pipelines of any organisation, each job locked in. See "Build machines" in docs/DEPLOY.md.
#
# Use a server that does nothing else. Run this as root from a copy of this repository:
#   SLIPWAY_URL=https://slipway.example.com SLIPWAY_RUNNER_TOKEN=slipway_runner_... deploy/build-machine.sh
#
# It can be run again to update. `deploy/build-machine.sh firewall` only sets the firewall, which
# the system does by itself at every start.
set -eu

# Where jobs may not go: this machine's network, the cloud's own addresses, everything private.
PRIVATE="0.0.0.0/8 10.0.0.0/8 100.64.0.0/10 127.0.0.0/8 169.254.0.0/16 172.16.0.0/12
192.0.0.0/24 192.168.0.0/16 198.18.0.0/15 224.0.0.0/4 240.0.0.0/4"

firewall() {
  # Rules of this chain come before Docker's own, and Docker leaves them alone.
  iptables -N SLIPWAY-JOBS 2>/dev/null || iptables -F SLIPWAY-JOBS
  iptables -A SLIPWAY-JOBS -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
  for net in $PRIVATE; do
    iptables -A SLIPWAY-JOBS -d "$net" -j DROP
  done
  # Names, web and Git. No mail, so that nobody sends spam from here, and none of the other
  # doors that mining pools and attacks on others use.
  iptables -A SLIPWAY-JOBS -p udp --dport 53 -j ACCEPT
  iptables -A SLIPWAY-JOBS -p tcp -m multiport --dports 22,53,80,443 -j ACCEPT
  iptables -A SLIPWAY-JOBS -j DROP
  iptables -N DOCKER-USER 2>/dev/null || true
  iptables -C DOCKER-USER -i docker0 -j SLIPWAY-JOBS 2>/dev/null || iptables -I DOCKER-USER -i docker0 -j SLIPWAY-JOBS
  # And not to this machine itself, on any of its addresses.
  iptables -C INPUT -i docker0 -j DROP 2>/dev/null || iptables -I INPUT -i docker0 -j DROP
}

if [ "${1:-}" = firewall ]; then
  firewall
  exit 0
fi

[ "$(id -u)" = 0 ] || { echo "Run this as root." >&2; exit 1; }
: "${SLIPWAY_URL:?Set it to the address of your Slipway server}"
: "${SLIPWAY_RUNNER_TOKEN:?Make one on the Slipway server with: slipway add-build-machine some-name}"
HERE=$(cd "$(dirname "$0")/.." && pwd)

echo "Installing Docker and gVisor"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq ca-certificates curl gnupg iptables docker.io >/dev/null
if ! command -v runsc >/dev/null; then
  curl -fsSL https://gvisor.dev/archive.key | gpg --dearmor --yes -o /usr/share/keyrings/gvisor-archive-keyring.gpg
  echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/gvisor-archive-keyring.gpg] https://storage.googleapis.com/gvisor/releases release main" >/etc/apt/sources.list.d/gvisor.list
  apt-get update -qq
  apt-get install -y -qq runsc >/dev/null
fi
RUNSC=$(command -v runsc)

# Containers can't see each other (icc), and Docker opens no port by itself.
mkdir -p /etc/docker
cat >/etc/docker/daemon.json <<JSON
{
  "icc": false,
  "ipv6": false,
  "userland-proxy": false,
  "runtimes": { "runsc": { "path": "$RUNSC" } }
}
JSON

install -m 755 "$0" /usr/local/sbin/slipway-build-machine
cat >/etc/systemd/system/slipway-firewall.service <<UNIT
[Unit]
Description=Keeps Slipway jobs away from this machine and its network
After=docker.service
PartOf=docker.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/local/sbin/slipway-build-machine firewall

[Install]
WantedBy=docker.service
UNIT
systemctl daemon-reload
systemctl enable -q docker slipway-firewall
systemctl restart docker slipway-firewall

echo "Building the runner"
docker build -q --target runner -t slipway-runner "$HERE" >/dev/null

# Settings go into a file that only root can read, not onto a command line that everyone sees.
umask 077
mkdir -p /etc/slipway /var/lib/slipway-runner
cat >/etc/slipway/runner.env <<ENV
SLIPWAY_URL=$SLIPWAY_URL
SLIPWAY_RUNNER_TOKEN=$SLIPWAY_RUNNER_TOKEN
SLIPWAY_RUNNER_MODE=sandbox
SLIPWAY_RUNNER_DIR=/var/lib/slipway-runner
SLIPWAY_RUNNER_JOBS=${SLIPWAY_RUNNER_JOBS:-1}
SLIPWAY_RUNNER_CPUS=${SLIPWAY_RUNNER_CPUS:-2}
SLIPWAY_RUNNER_MEMORY=${SLIPWAY_RUNNER_MEMORY:-4g}
SLIPWAY_RUNNER_DISK_GB=${SLIPWAY_RUNNER_DISK_GB:-20}
SLIPWAY_RUNNER_LABELS=${SLIPWAY_RUNNER_LABELS:-}
ENV
docker rm -f slipway-runner >/dev/null 2>&1 || true
# The runner itself is trusted and works Docker from outside the sandboxes. Jobs get neither
# this socket nor the token.
docker run -d --name slipway-runner --restart unless-stopped --network host \
  --env-file /etc/slipway/runner.env \
  -v /var/run/docker.sock:/var/run/docker.sock -v /var/lib/slipway-runner:/var/lib/slipway-runner \
  slipway-runner >/dev/null
sleep 20
docker logs --tail 5 slipway-runner
