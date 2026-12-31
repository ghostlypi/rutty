. $S/env.sh; start nm1
WAYLAND_DEBUG=1 timeout 8 $R --config $S/q0.toml --screenshot $S/nm.ppm 2500 -e bash -ic 'echo "$TERM_PROGRAM"; zellij --version; sleep 5' 2>&1 | grep -oE 'set_(app_id|title)\(.*' | sort -u; stop nm1; png $S/nm.ppm $S/nm.png
