#!/usr/bin/bash
# Checks who one is in the guest, and doas and shadow: runs there as `user`, as usercheck.
# What asks for a password does so of a terminal, and tmux is that.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
cd /tmp || exit 1

# The first shell, as it was before this one.
shell=$(tr '\0' '\n' <"/proc/$PPID/environ" | grep -E '^(HOME|USER|LOGNAME|SHELL|LANG)=' | sort | paste -sd' ')
ok "$(id) $(umask)" "uid=1000(user) gid=1000(user) groups=1000(user) 0022" "who we are"
[ "$PPID" = "$(pidof busybox | cut -d" " -f1)" ] || ok "$shell" "HOME=/home/user LANG=C.UTF-8 LOGNAME=user SHELL=/usr/bin/bash USER=user" "and what the shell says of it"
ok "$(stat -c '%U:%G %a' /home/user ~/.bashrc ~/.bash_profile | paste -sd' ')" "user:user 755 user:user 644 user:user 644" "our home"
ok "$(stat -c '%U %a' "$(tty)")" "user 620" "our terminal"
ok "$(cat /etc/shadow 2>&1; echo x 2>&1 >>/etc/passwd)" \
  $'cat: /etc/shadow: Permission denied\n/bin/usercheck: line '"$LINENO: /etc/passwd: Permission denied" "we are not root"
ok "$(stat -c %a /tmp /dev/shm /run | paste -sd' ') $(touch /dev/shm/x /tmp/x && rm /dev/shm/x /tmp/x && echo written)" "1777 1777 755 written" "where anybody may write"

# Gentoo's bashrc, in the shells that read it.
says='echo "${PS1@Q}|${PROMPT_COMMAND[*]}|$(type -t ls)|${LS_COLORS:0:3}|$(shopt -q histappend; echo $?)"'
color="'\[\e[01;32m\]\u@\h\[\e[01;34m\] \w \\\$\[\e[00m\] '"
for how in -i -il; do
  ok "$(TERM=xterm-256color bash $how -c "$says" 2>/dev/null </dev/null)" "$color|genfun_set_win_title|alias|rs=|0" "bash $how reads it"
done
ok "$(TERM=vt100 COLORTERM= bash -i -c 'echo "$PS1"' 2>/dev/null </dev/null)" '\u@\h \w \$ ' "without colors where there are none"
ok "$(TERM=xterm-256color doas bash -i -c 'echo "$PS1"' 2>/dev/null </dev/null | cat -v)" '\[\e[01;31m\]\h\[\e[01;34m\] \w \$\[\e[00m\] ' "root's is red"

# doas
ok "$(doas id -u; doas sh -c 'echo $USER $HOME $DOAS_USER $LANG')" $'0\nroot /root user C.UTF-8' "doas asks for nothing"
ok "$(doas -u nobody id -un; doas doas -u user id -un; doas -n true; echo $?)" $'nobody\nuser\n0' "to anybody, and for root too"
ok "$(doas -u nobody doas true 2>&1)" "doas: Operation not permitted" "but only user and root may"
ok "$(find /usr/bin /usr/sbin /bin -perm /6000 | sort | xargs -n1 basename | paste -sd' ')" \
  "chage chfn chsh doas expiry gpasswd newgrp passwd su" "what is set-user-id"
for d in /tmp /home /usr/bin; do
  doas cp /usr/bin/bash $d/sbash; doas chmod 4755 $d/sbash
  ok "$($d/sbash -pc 'echo $EUID $UID')" "0 1000" "another one, in $d"; doas rm $d/sbash
done

# shadow
doas userdel -r bob 2>/dev/null; doas groupdel band 2>/dev/null
doas useradd -m -c 'Bob B' bob; ok "$? $(id bob) $(getent passwd bob 2>/dev/null || grep ^bob /etc/passwd)" \
  "0 uid=1001(bob) gid=1001(bob) groups=1001(bob) bob:x:1001:1001:Bob B:/home/bob:/usr/bin/bash" "useradd"
ok "$(ls -A ~bob | paste -sd' ') $(stat -c %U ~bob/.bashrc)" ".bash_profile .bashrc bob" "and its home"
echo bob:sesame | doas chpasswd; ok "$? $(doas grep -c '^bob:\$6\$' /etc/shadow)" "0 1" "chpasswd"
doas groupadd band && doas usermod -aG band bob && doas gpasswd -a user band >/dev/null
ok "$(id -nG bob) / $(id -nG user)" "bob band / user band" "groups"
ok "$(sg band 'id -gn')" band "newgrp, without another login"
ok "$(doas pwck -r; doas grpck -r; echo $?)" 0 "pwck and grpck find nothing wrong"

t() { tmux -L users -f /dev/null "$@"; }
see() {
  local i
  for ((i = 0; i < 200; i++)); do
    if t capture-pane -p | grep -qE -- "$1"; then return; fi
    sleep .1
  done
  echo "never saw $1 in:"; t capture-pane -p | grep .
  return 1
}
# The same for the last line, for questions that have been there before. What is typed ahead of
# such a question is thrown away.
asks() {
  local i
  for ((i = 0; i < 200; i++)); do
    if t capture-pane -p | grep . | tail -n 1 | grep -qE -- "$1"; then return; fi
    sleep .1
  done
  echo "was not asked $1 in:"; t capture-pane -p | grep .
  return 1
}
if command -v tmux >/dev/null; then
  keys() { t send-keys "$@" Enter; }
  t new-session -d -x 80 -y 24 bash --norc
  see 'bash.*\$' && keys 'su - bob'; asks '^Password:' && keys wrong; see 'Authentication failure'; ok $? 0 "su, with a wrong password"
  keys 'su - bob'; asks '^Password:' && keys sesame; see 'bob@jarvis ~ \$'; ok $? 0 "with the right one"
  keys passwd; asks 'Old password:' && keys sesame; asks 'New password:' && keys 'open 7 Doors'; asks 'Re-enter' && keys 'open 7 Doors'
  see 'password changed'; ok $? 0 "passwd, by bob"
  keys 'clear; chsh -s /bin/sh; clear; grep ^bob /etc/passwd'
  see ':/bin/sh'; ok $? 0 "chsh"
  keys 'clear; doas id'; see 'Operation not permitted'; ok $? 0 "bob has no doas"
  doas sh -c 'echo "permit persist bob" >>/etc/doas.conf'
  keys 'clear; doas id -u'; asks 'doas .bob@jarvis. password:' && keys 'open 7 Doors'; see '^0$'; ok $? 0 "until doas.conf says so"
  keys 'clear; doas id -un'; see '^root'; ok $? 0 "and then it asks once"
  doas sed -i '$d' /etc/doas.conf
  t kill-server
fi
doas userdel -r bob 2>/dev/null; ok "$? $(id -u bob 2>/dev/null) $(ls /home | grep bob)" "0  " "userdel"
doas gpasswd -d user band >/dev/null; doas groupdel band
echo "usercheck: $failed failed"
