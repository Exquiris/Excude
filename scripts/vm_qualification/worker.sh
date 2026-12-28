#!/bin/sh
# Fixed synthetic worker for qualification. No shell evaluation of input.
case "$1:$2" in A:12|B:12) ;; *) exit 2 ;; esac
printf '%s\n' "$2" > "/work/$1/result"
