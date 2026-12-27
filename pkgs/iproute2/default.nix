# Without the tools for hardware that is not there: devlink, rdma, dcb and others.
{ mkPackage, ubuntu, libmnl, bison, flex }:

mkPackage {
  pname = "iproute2";
  version = "6.19.0";
  src = ubuntu "main/i/iproute2/iproute2_6.19.0.orig.tar.xz"
    "9332213d35480b647086a70c302de8568de83455a98774d35de216c4ce191006";
  patches = [ ./iproute2.patch ];
  nativeBuildInputs = [ bison flex ];
  # What its configure would write, which asks pkg-config and runs what it builds.
  configurePhase = ''
    cat >config.mk <<END
    PKG_CONFIG:=false
    AR:=$AR
    CC:=$CC
    YACC:=bison
    LIBDIR:=/usr/lib
    TC_CONFIG_NO_XT:=y
    HAVE_MNL:=y
    CONF_COLOR:=COLOR_OPT_NEVER
    CFLAGS += -DHAVE_SETNS -DHAVE_HANDLE_AT -DHAVE_LIBMNL -I${libmnl}/include -include asm/types.h
    LDLIBS += ${libmnl}/lib/libmnl.a
    END
    printf '%%.o: %%.c\n\t$(CC) $(CFLAGS) $(EXTRA_CFLAGS) $(CPPFLAGS) -c -o $@ $<\n' >>config.mk
    sed -i 's/^SUBDIRS += .*//' Makefile
    unset CFLAGS LDFLAGS
  '';
  makeFlags = [ "HOSTCC=cc" "SHARED_LIBS=n" "SBINDIR=/usr/sbin" ];
  # In share are the names of its numbers: tables, protocols and so on.
  keep = [ "sbin" "share/iproute2" ];
  drop = [ "share/man/man8/@(arpd|devlink|rdma|dcb|vdpa|dpll|netshaper|tipc)*" ];
}
