# shellcheck shell=bash
# A step of scripts/build-sets.sh.

# clang, lld and binutils as one program that runs in the guest. It is compiled with a
# profile of what it does there, which scripts/build-pgo.sh made, or, with FOR_PGO=1, for
# making one, into a directory of its own.
compiler() {
  local dir=compiler
  [ -z "${FOR_PGO:-}" ] || dir=compiler-probes
  : >"$work/$dir.log"
  local tblgen=${NATIVE_TBLGEN:-$bin}
  # A program is one reservation of address space, rounded out to what bounds can
  # express. For a large one that would start at 0, below what may be mapped.
  local base=-Wl,--image-base=0x400000
  # The cross compiler fails an assertion on what the flag turns off. The guest's own
  # is patched.
  local off=() o flags="-mllvm -insert-assert-align=false -fpseudo-probe-for-profiling"
  if [ -z "${FOR_PGO:-}" ]; then
    # In a form that takes no time to read. Names of static functions would depend on where
    # the source is.
    xz -dc linux/sets/llvm.prof.xz >"$work/llvm.prof.txt"
    llvm-profdata merge --sample --extbinary --use-md5 -o "$work/llvm.prof" "$work/llvm.prof.txt"
    flags+=" -fno-unique-internal-linkage-names -fprofile-sample-use=$work/llvm.prof"
    # What starts together goes next to each other.
    xz -dc linux/sets/llvm.order.xz >"$work/llvm.order"
    base+=" -Wl,--symbol-ordering-file=$work/llvm.order,--no-warn-symbol-ordering"
  fi
  for o in LLVM_APPEND_VC_REV LLVM_ENABLE_{ASSERTIONS,BACKTRACES,CRASH_OVERRIDES,LIBEDIT,LIBXML2,LIBPFM,PIC,PLUGINS,THREADS,UNWIND_TABLES,ZLIB,ZSTD} \
    LLVM_INCLUDE_{TESTS,BENCHMARKS,EXAMPLES,DOCS,UTILS} CLANG_ENABLE_{STATIC_ANALYZER,OBJC_REWRITER,LIBXML2} \
    CLANG_INCLUDE_TESTS CLANG_PLUGIN_SUPPORT CLANG_BUILD_EXAMPLES CLANG_TOOL_CLANG_{SCAN_DEPS,INSTALLAPI}_BUILD \
    LLVM_TOOL_{SANCOV,DSYMUTIL}_BUILD \
    LLVM_TOOL_LLVM_{RC,MT,ML,LIPO,LIBTOOL_DARWIN,IFS,GSYMUTIL,DWP,DEBUGINFOD,DEBUGINFOD_FIND,PROFDATA,CGDATA}_BUILD; do
    off+=("-D$o=OFF")
  done
  quiet $dir cmake -G Ninja -S "$guest/llvm" -B "$work/$dir" "${off[@]}" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_FLAGS_RELEASE="-O2 -DNDEBUG" \
    -DLLVM_ENABLE_PROJECTS="clang;lld" -DLLVM_TARGETS_TO_BUILD=RISCV \
    -DLLVM_DEFAULT_TARGET_TRIPLE="$triple" -DLLVM_HOST_TRIPLE="$triple" -DLLVM_TOOL_LLVM_DRIVER_BUILD=ON \
    -DCLANG_LINKS_TO_CREATE="clang++;clang-cpp;cc;c++" -DLLD_SYMLINKS_TO_CREATE=ld.lld \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=riscv32 -DUNIX=1 \
    -DCMAKE_C_COMPILER="$sys/cc" -DCMAKE_CXX_COMPILER="$cxx/c++" -DCMAKE_ASM_COMPILER="$sys/cc" \
    -DCMAKE_AR="$bin/llvm-ar" -DCMAKE_RANLIB="$bin/llvm-ranlib" -DCMAKE_NM="$bin/llvm-nm" \
    -DCMAKE_C_FLAGS="$flags" -DCMAKE_CXX_FLAGS="$flags" -DCMAKE_EXE_LINKER_FLAGS="-L$cxx/lib $base" \
    -DLLVM_NATIVE_TOOL_DIR="$tblgen" -DLLVM_TABLEGEN="$tblgen/llvm-tblgen" -DCLANG_TABLEGEN="$tblgen/clang-tblgen" \
    -DCLANG_DEFAULT_LINKER=lld -DCLANG_DEFAULT_RTLIB=compiler-rt -DCLANG_DEFAULT_UNWINDLIB=libunwind \
    -DCLANG_DEFAULT_CXX_STDLIB=libc++ -DCMAKE_INSTALL_PREFIX=/usr
  quiet $dir ninja ${KEEP_GOING:+-k 0} -C "$work/$dir" -j"$jobs" llvm-driver
}
