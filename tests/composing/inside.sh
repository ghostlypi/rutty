# Inside the container, see run.sh: inside.sh ENGINE STEPS
export XDG_RUNTIME_DIR=/tmp/run HOME=/tmp/home LANG=C.UTF-8; mkdir -p -m700 $XDG_RUNTIME_DIR $HOME/.config/fcitx5
cat > $HOME/.config/fcitx5/profile <<'P'
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=ENGINE
[Groups/0/Items/0]
Name=keyboard-us
Layout=
[Groups/0/Items/1]
Name=ENGINE
Layout=
[GroupOrder]
0=Default
P
sed -i "s/ENGINE/$1/" $HOME/.config/fcitx5/profile
export DBUS_SESSION_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
setcap -r /usr/bin/sway
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
printf 'output HEADLESS-1 resolution 1000x500\nseat * hide_cursor 1\n' > /tmp/sway.conf
sway -c /tmp/sway.conf > /tmp/sway.log 2>&1 & sleep 1.5
export WAYLAND_DISPLAY=$(ls $XDG_RUNTIME_DIR | grep -E '^wayland-[0-9]+$' | head -1); echo "display $WAYLAND_DISPLAY"
(wtype -s 100000 &) ; sleep .3
printf '[font]\nsize = 16\n' > /tmp/c.toml
WAYLAND_DEBUG=1 /rutty --config /tmp/c.toml -e sh -c 'printf "some text above\r\n$ echo \033[31mred\033[m before after\033[6D"; stty raw -echo; cat > /out/got' > /tmp/rutty.log 2>&1 & sleep 1.5
fcitx5 -d > /tmp/fcitx.log 2>&1; sleep 4; fcitx5-remote -o; fcitx5-remote -s $1; sleep .5; echo "engine: $(fcitx5-remote -n)"
k() { wtype -d 60 "$1"; sleep .6; }
i=1; shift
for step; do case $step in key:*) wtype -k ${step#key:}; sleep .6;; shot) grim /out/$i.png; i=$((i+1));; *) k "$step";; esac; done
grep -o 'zwp_text_input_v3[^ ]*\.\(set_cursor_rectangle\|preedit_string\|commit_string\|enable\)(.*' /tmp/rutty.log | uniq | tail -14
