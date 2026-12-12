#!/sbin/openrc-run

name="CloudflareDDNS Service"
description="CloudflareDDNS Service"

command="{{current_exe}}"
command_args="run --loops --datadir {{datadir}}"
command_background=true
pidfile="/run/${RC_SVCNAME}.pid"

stopsig="SIGINT"
retry="SIGINT/20/KILL/5"

depend() {
    need net
    after firewall
}