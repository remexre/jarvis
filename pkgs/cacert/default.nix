# Mozilla's certificates, as Debian and Ubuntu have them.
{ runCommand, ubuntu-files }:

runCommand "cacert-20260223" { } ''
  mkdir -p $out/share/ssl
  cat ${ubuntu-files "main/c/ca-certificates/ca-certificates_20260223_all.deb"
    "f7025ab9b24cd73215510931037b02d6960d89584d0d00afba81851abdbe6ef1"}/share/ca-certificates/mozilla/*.crt >$out/share/ssl/cert.pem
''
