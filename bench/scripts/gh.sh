# run <terminal> <script args...>
run() { local t=$1; shift; case $t in
 rutty) /home/pi/Sandbox/rutty/target/release/rutty --config $S/q0.toml -e bash "$@";;
 alacritty) alacritty --config-file $S/ala.toml -e bash "$@";;
 ghostty) ghostty --config-default-files=false --gtk-single-instance=false --window-width=100 --window-height=30 -e bash "$@";; esac; }
