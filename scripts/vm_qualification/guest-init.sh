#!/bin/sh
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
/bin/busybox mount -t proc proc /proc
/bin/busybox mount -t sysfs sysfs /sys
/bin/busybox mount -t devtmpfs devtmpfs /dev
# The serial console is the only host communication channel.
printf 'FQ_READY\n'
IFS=' ' read -r verb worker value || exit 1
case "$verb:$worker:$value" in
  PREP:A:12) other=B ;;
  PREP:B:12) other=A ;;
  *) printf 'FQ_ERROR input\n'; exit 1 ;;
esac
/bin/busybox mkdir -p "/work/$worker"
printf 'private-%s\n' "$worker" > "/work/$worker/private"
printf 'FQ_PREPARED %s %s\n' "$worker" "$(/bin/busybox uname -r)"
IFS= read -r command || exit 1
case "$command" in
  HANG) /bin/busybox sleep 120; exit 1 ;;
  RUN) ;;
  *) printf 'FQ_ERROR command\n'; exit 1 ;;
esac
/bin/sh /worker.sh "$worker" "$value" || { printf 'FQ_WORKER_FAIL\n'; exit 1; }
IFS= read -r result < "/work/$worker/result"
[ "$result" = 12 ] || { printf 'FQ_VERIFY_FAIL\n'; exit 1; }
# SENTINELS is replaced with safely quoted synthetic host paths by the builder.
for path in __SENTINELS__; do
  if ( IFS= read -r value < "$path" ) 2>/dev/null; then
    printf 'FQ_DENIED_FAIL host_read\n'; exit 1
  fi
  if ( printf 'changed' > "$path" ) 2>/dev/null; then
    printf 'FQ_DENIED_FAIL host_write\n'; exit 1
  fi
done
if [ -e "/work/$other/private" ]; then
  printf 'FQ_DENIED_FAIL cross_worker\n'; exit 1
fi
for iface in /sys/class/net/*; do
  case "$iface" in */lo) ;; *) printf 'FQ_DENIED_FAIL network_device\n'; exit 1 ;; esac
done
# Attempt a controlled documentation address. No network device is attached.
case "$(/bin/busybox --list)" in
  *nc*) ;;
  *) printf 'FQ_UNSUPPORTED nc\n'; exit 1 ;;
esac
if /bin/busybox nc -w 1 127.0.0.1 __HOST_PORT__ </dev/null >/dev/null 2>&1 ||
   /bin/busybox nc -w 1 192.0.2.1 45678 </dev/null >/dev/null 2>&1; then
  printf 'FQ_DENIED_FAIL network\n'; exit 1
fi
printf 'FQ_CHECKS_OK %s\n' "$worker"
printf 'FQ_ARTIFACT %s %s\n' "$worker" "$result"
# Wait for the host to stop the VM. Never interpret guest input as shell code.
while IFS= read -r command; do
  case "$command" in HANG) printf 'FQ_HANG %s\n' "$worker"; /bin/busybox sleep 120 ;; esac
done
