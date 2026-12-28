#!/usr/bin/bash
# Checks vim, tmux and git, from the disk called tools: runs in the guest, as toolcheck,
# with some of the names vim, tmux and git, or all. tmux is the terminal for vim and for
# another tmux, so this needs no real one. It works in DIR, or on a tmpfs.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
dir=${DIR:-/tmp}/toolcheck
rm -rf "$dir"; mkdir -p "$dir"; cd "$dir" || exit 1
export HOME=$dir TERM=xterm-256color
unset TMUX

# A tmux with nobody at it. `keys` types, `see PATTERN` waits until a line of the screen
# has it.
t() { tmux -L check -f /dev/null "$@"; }
keys() { t send-keys "$@"; }
see() {
  local i
  for ((i = 0; i < 300; i++)); do
    if t capture-pane -p | grep -qE -- "$1"; then return; fi
    sleep .1
  done
  echo "never saw $1 in:"; t capture-pane -p | grep .
  return 1
}
# Waits until a command says something. `soon` checks that it does.
until_says() {
  local want=$1 i
  shift
  for ((i = 0; i < 300; i++)); do
    got=$("$@" 2>&1); [ "$got" != "$want" ] || return 0
    sleep .1
  done
  return 1
}
soon() {
  local want=$1 name=$2 got
  shift 2
  until_says "$want" "$@"
  ok "$got" "$want" "$name"
}
saw() { see "$1"; ok $? 0 "$2"; }
# Waits until a tmux, `t` or `inner`, is gone, so that the next one does not talk to it.
server() { ps -o args | grep "^tmux -L $1 "; }
gone() { until_says "" server "$1"; }
quit() { "$@" kill-server 2>/dev/null; gone check; }

check_vim() {
  # As a person would, with syntax colors and the usual defaults.
  t new-session -d -x 80 -y 24 vim new.c
  see '^~' && keys i 'int main(void)' Enter '{' Enter 'return 0\;' Enter '}' Escape
  saw 'return 0;' "vim: typing"
  keys ':echo synIDattr(synID(3, 5, 1), "name") &filetype' Enter; saw '^cStatement c' "vim: knows C and colors it"
  keys ggyG3p u C-r ':%s/0/42/g' Enter ':w' Enter; saw 'written' "vim: saves"
  ok "$(grep -c 'return 42;' new.c) $(sed -n 4p new.c | tr '\t' '>')" "4 >return 42;" "vim: copies, undoes, replaces and indents"
  # Colored, the help hides the stars around `undo-tree`. A slow machine gives up on the colors
  # (redrawtime) and shows them.
  keys ':help undo-tree' Enter; saw '^4\. Undo branches .*undo-tree' "vim: help"
  keys ':q' Enter ':terminal ++rows=5' Enter; see '[#$] *$' && keys 'echo $((6 * 7))' Enter; saw '^42' "vim: a terminal in it"
  quit t

  # Both of its regular expression engines, on the same text, against grep.
  seq 1 500 | sed -E 's/(.)$/\1 foo\1bar/; 7~11s/$/ (x(y)z)/' >text
  cat >regex.vim <<'V'
let out = []
for p in ['\v(\d)\1+ foo', '\vfoo[3-7]bar%( \(x)@=', '\v^(\d+)0 .*o\zs0b', '\v<\d{2,3}>(.*y)@!', '\v(1\d*){-2,}\s@<=foo']
  for e in ['\%#=1', '\%#=2']
    let n = 0 | let s = 0
    for l in getline(1, '$')
      let m = matchstrpos(l, e .. p)
      if m[1] >= 0 | let n += 1 | let s += m[1] * m[2] | endif
    endfor
    call add(out, n .. ':' .. s)
  endfor
endfor
call writefile([join(out)], 'regex.out') | qa!
V
  vim -es -u NONE -S regex.vim text
  read -ra r <regex.out
  ok "${r[0]} ${r[2]} ${r[4]} ${r[6]}" "${r[1]} ${r[3]} ${r[5]} ${r[7]}" "vim: both regex engines agree"
  ok "${r[0]%:*} ${r[2]%:*}" "$(grep -cE '([0-9])\1+ foo' text) $(grep -cE 'foo[3-7]bar \(x' text)" "vim: and with grep"

  # A crash, then the swap file.
  t new-session -d -x 80 -y 24 vim -u DEFAULTS lost
  see '^~' && keys i 'do not lose this' Escape ':preserve' Enter; see 'preserved'
  pkill -9 vim 2>/dev/null || kill -9 "$(pidof vim)"
  quit t
  vim -es -u NONE -r lost -c 'w! found' -c 'qa!' >/dev/null 2>&1
  ok "$(cat found)" "do not lose this" "vim: recovers what was not saved"
  rm -f .lost.sw?

  cat >script.vim <<'V'
vim9script
def Fib(n: number): number
  return n < 2 ? n : Fib(n - 1) + Fib(n - 2)
enddef
var d = {b: [1, 2, {c: 'x'}]}
set spell
writefile([$'{Fib(15)} {json_encode(d)} {spellbadword("a mispeled word")[0]} {sha256("abc")[: 7]}'], 'script.out')
call('system', ['echo from the shell > shell.out'])
qa!
V
  vim -es -u DEFAULTS -S script.vim
  ok "$(cat script.out shell.out)" $'610 {"b":[1,2,{"c":"x"}]} mispeled ba7816bf\nfrom the shell' "vim: scripts and spelling"
  head -c 5000 /usr/bin/xxd >x; xxd x | xxd -r | cmp - x; ok $? 0 "xxd: there and back"
}

check_tmux() {
  # The outer tmux is a terminal for the inner one.
  inner() { tmux -L inner -f /dev/null "$@"; }
  t new-session -d -x 100 -y 30 tmux -L inner -f /dev/null new-session -s work
  saw '\[work\] 0:' "tmux: starts"
  see '[#$] *$'; keys 'echo le""ft' Enter; see '^left'; keys C-b %; see '│.*[#$] *$'; keys 'echo ri""ght' Enter
  saw '^left +│right' "tmux: splits side by side"
  keys C-b '"'
  soon $'50x29\n49x14\n49x14' "tmux: and again" inner list-panes -F '#{pane_width}x#{pane_height}'
  t resize-window -x 80 -y 24
  soon 80x23 "tmux: follows the size of the terminal" inner display -p '#{window_width}x#{window_height}'
  # A quarter of a second later, if that was not the first change.
  local size; size=$(inner display -p '#{pane_height} #{pane_width}')
  soon "$size" "tmux: and tells the terminal of the program in it" stty -F "$(inner display -p '#{pane_tty}')" size
  keys 'stty size' Enter; saw "$size" "tmux: which then knows"
  keys C-b z; soon 80 "tmux: zoom" inner display -p '#{pane_width}'
  keys C-b d; soon 'work 0' "tmux: detaches" inner ls -F '#{session_name} #{session_attached}'
  gone check
  t new-session -d -x 80 -y 24 tmux -L inner attach
  saw 'stty size' "tmux: attaches again"
  keys ' seq 1 500' Enter; see '^500'; keys C-b '['; see '\[0/'; keys PPage PPage; saw '\[[0-9]+/[0-9]+\]' "tmux: scrolls back"
  keys q; until_says 0 inner display -p '#{pane_in_mode}'
  inner set-buffer 'echo past""ed'; keys C-b ']' Enter; saw '^pasted' "tmux: pastes"
  inner new-window -n wide 'printf "\303\251 \342\224\202 \346\274\242\n"; sleep 100'
  saw 'é │ 漢' "tmux: characters beyond ASCII"
  # While one looked back, its name was `[tmux]`. It changes twice a second at most.
  soon $'bash\nwide' "tmux: windows and their names" inner list-windows -F '#W'
  ok "$(inner run-shell 'echo #{session_windows}')" 2 "tmux: formats"
  ok "$(printf 'display -p hi\n' | inner -C attach | grep -c '^hi')" 1 "tmux: control mode"
  inner kill-server; quit t
}

check_git() {
  export GIT_AUTHOR_NAME=T GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=T GIT_COMMITTER_EMAIL=t@example.com
  export GIT_AUTHOR_DATE='1700000000 +0000' GIT_COMMITTER_DATE='1700000000 +0000' GIT_PAGER=cat
  git config --global init.defaultBranch main
  git config --global protocol.file.allow always
  git init -q a && cd a || return
  seq 1 200 >n; mkdir d; echo hello >d/h; printf '#!/bin/sh\n' >run; chmod +x run; ln -s d/h link
  git add . && git commit -qm one
  # What git on another machine says for the same files, modes, names and times.
  ok "$(git rev-parse HEAD)" 006d93986c6f532c522318a8ab5ed093173f0fb7 "git: the first commit"
  git switch -qc side; sed -i 's/^50$/fifty/' n; git commit -qam side
  git switch -q main; sed -i 's/^150$/one fifty/' n; git commit -qam main
  git merge -q --no-edit side; ok "$? $(grep -c fifty n)" "0 2" "git: merges"
  git switch -qc other HEAD~2; sed -i 's/^150$/other/' n; git commit -qam other
  git merge main >/dev/null; ok "$? $(git diff --name-only --diff-filter=U) $(grep -c '^<<<<<<<' n)" "1 n 1" "git: says what conflicts"
  git merge --abort; git rebase -q main 2>/dev/null; ok "$(git status | head -1)" "interactive rebase in progress; onto $(git rev-parse --short main)" "git: stops a rebase"
  git checkout --theirs n 2>/dev/null; git add n; GIT_EDITOR=true git rebase --continue >/dev/null 2>&1
  ok "$(git log --format=%s | paste -sd' ')" "other Merge branch 'side' main side one" "git: and goes on"
  echo x >>d/h; git stash -q; ok "$(cat d/h)" hello "git: puts changes away"; git stash pop -q; ok "$(tail -1 d/h)" x "git: and back"
  printf 's\ny\nn\n' | { sed -i 's/^10$/ten/; s/^20$/twenty/' n; git add -p n >/dev/null; }
  ok "$(git diff --cached | grep -c '^+[^+]') $(git diff n | grep -c '^+[^+]')" "1 1" "git: adds a part of a file"
  git commit -qm part; git commit -qam rest
  ok "$(git blame -s n | awk '{print $1}' | sort | uniq -c | awk '{print $1}' | sort -n | paste -sd' ')" "1 1 2 196" "git: blame"
  git tag -am v1 v1; git bisect start HEAD v1~4 >/dev/null 2>&1
  git bisect run sh -c '! grep -q ten n' >/dev/null 2>&1; ok "$(git log -1 --format=%s refs/bisect/bad)" part "git: bisects"
  git bisect reset 2>/dev/null
  git gc -q --prune=now; ok "$(ls .git/objects/pack | sed 's/.*\.//' | sort | paste -sd' ') $(git count-objects)" \
    "idx pack rev 0 objects, 0 kilobytes" "git: packs"
  git fsck --strict 2>&1 | grep -v dangling; ok "${PIPESTATUS[0]}" 0 "git: and finds nothing wrong"
  cd ..
  git clone -q --bare a b.git; git clone -q b.git c; cd c || return
  echo more >m; git add m; git commit -qm more; git push -q origin HEAD:refs/heads/new; ok "$?" 0 "git: clones and pushes, in this machine"
  cd ../a; git remote add b ../b.git; git fetch -q b; ok "$(git log -1 --format=%s b/new)" more "git: fetches"
  git worktree add -q ../w main; git submodule --quiet add ../b.git sub; ok "$(ls ../w | wc -l) $(git submodule status | awk '{print $2}')" "4 sub" "git: worktrees and submodules"
  ok "$(git grep -c fifty main -- n) $(git archive main | tar -tf - | wc -l)" "main:n:2 5" "git: grep and archive"
  cd ..
}

for what in ${*:-vim tmux git}; do "check_$what"; done
cd /; rm -rf "$dir"
echo "toolcheck: $failed failed"
