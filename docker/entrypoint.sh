#!/bin/sh
set -eu

if [ "$(id -u)" -ne 0 ]; then
    exec "$@"
fi

docker_gid=${ACKCHAT_DOCKER_GID:-}
if [ -z "$docker_gid" ] && [ -S /var/run/docker.sock ]; then
    docker_gid=$(stat -c '%g' /var/run/docker.sock)
fi

# Only the startup script runs as root; the server gets the socket group.
group_option=--init-groups
if [ -n "$docker_gid" ]; then
    group_option="--groups=$docker_gid"
fi
exec setpriv --reuid=ackchat --regid="$(id -g ackchat)" "$group_option" -- "$@"
