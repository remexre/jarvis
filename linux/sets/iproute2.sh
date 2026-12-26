# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

build_iproute2() {
  local mnl=$work/libmnl/root/usr root=$work/iproute2/root/usr
  # What its configure would write, which asks pkg-config and runs what it builds.
  cat >"$work/iproute2/config.mk" <<END
PKG_CONFIG:=false
AR:=$bin/llvm-ar
CC:=$sys/cc
YACC:=bison
LIBDIR:=/usr/lib
TC_CONFIG_NO_XT:=y
HAVE_MNL:=y
CONF_COLOR:=COLOR_OPT_NEVER
CFLAGS += -DHAVE_SETNS -DHAVE_HANDLE_AT -DHAVE_LIBMNL -I$mnl/include -include asm/types.h
LDLIBS += $mnl/lib/libmnl.a
%.o: %.c
	\$(CC) \$(CFLAGS) \$(EXTRA_CFLAGS) \$(CPPFLAGS) -c -o \$@ \$<
END
  # Without the tools for hardware that is not there: devlink, rdma, dcb and others.
  sed -i "s/^SUBDIRS += .*//" "$work/iproute2/Makefile"
  local make=(make -C "$work/iproute2" HOSTCC=cc SHARED_LIBS=n SBINDIR=/usr/sbin
    DESTDIR="$work/iproute2/root")
  quiet iproute2 "${make[@]}" -j"$jobs"
  quiet iproute2 "${make[@]}" install
}
iproute2() {
  gnu libmnl --disable-shared --enable-static
  in_tree iproute2
  collect iproute2 iproute2
  rm "$OUT"/man/iproute2/man8/{arpd,devlink,rdma,dcb,vdpa,dpll,netshaper,tipc}*
  # The names of its numbers: tables, protocols and so on.
  mkdir -p "$sets/iproute2/share"
  cp -r "$work/iproute2/root/usr/share/iproute2" "$sets/iproute2/share/"
}
