# The full kind, with its help, syntax files and English spelling. `vi` is vim.
{ mkPackage, ubuntu, target, stdenv, ncurses }:

mkPackage {
  pname = "vim";
  version = "9.1.2141";
  src = ubuntu "main/v/vim/vim_9.1.2141.orig.tar.xz"
    "d4de759838a10f610ef4a121b84c6ed937f68cc0e15a9af6763904081aa78758";
  patches = [ ./vim.patch ];
  libraries = [ ncurses ];
  gnu = false;
  configureFlags = [
    "--build=${stdenv.buildPlatform.config}" "--host=${target}" "--prefix=/usr"
    "--with-features=huge" "--with-tlib=ncursesw" "--with-compiledby=jarvis"
    "--disable-gui" "--without-x" "--without-wayland" "--disable-nls" "--disable-acl" "--disable-gpm"
    "--disable-sysmouse" "--disable-selinux" "--disable-libsodium" "--disable-canberra"
  ];
  # What it would find out by running programs.
  env = {
    vim_cv_toupper_broken = "no";
    vim_cv_terminfo = "yes";
    vim_cv_tgetent = "zero";
    vim_cv_getcwd_broken = "no";
    vim_cv_stat_ignores_slash = "no";
    vim_cv_memmove_handles_overlap = "yes";
    vim_cv_timer_create = "yes";
  };
  # For :version, which has no use for the paths here.
  postConfigure = ''
    sed -i -E 's/^(\t-@echo .char_u \*all_[cl]flags = \(char_u \*\)")\$\(CC\).*(";)/\1cc\2/' src/Makefile
    cd src
  '';
  postInstall = ''
    ln -s vim $root/usr/bin/vi
    ln -s vim.1 $root/usr/share/man/man1/vi.1
    # These come only with the translations.
    cp -r ../runtime/keymap $root/usr/share/vim/vim91/
  '';
  keep = [ "bin" "share/vim" ];
  # What needs a screen of pixels or is in another language, and vim's own tests.
  drop = [ "share/man/man1/evim.1" ] ++ map (f: "share/vim/vim91/${f}") [
    "macros" "tools" "gvimrc_example.vim" "evim.vim" "tutor/README.*" "tutor/tutor?.*" "tutor/@(it|ru|sr|sv)"
    "spell/@(en.ascii|en.latin1|he.vim|yi.vim)*" "@(syntax|indent)/testdir" "syntax/generator"
  ];
}
