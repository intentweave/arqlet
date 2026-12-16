#!/bin/sh
# cmpall.sh BIN TAG : runs views + req (all sizes) with BIN into out-TAG-*, compares with base outputs
A=$TMPDIR/arqlet-885
BIN=$1; TAG=$2
$A/corpus.sh $BIN $A/views $A/out-$TAG-views
mkdir -p $A/allreq; cp $A/req/*.json $A/allreq/
$A/corpus.sh $BIN $A/allreq $A/out-$TAG-req
for d in views req; do
  for f in $A/out-$TAG-$d/*.out; do
    n=$(basename $f)
    b=$A/base-$d/$n
    [ -f $b ] && { cmp -s $f $b || echo DIFF $d $n; }
  done
done
echo compared
