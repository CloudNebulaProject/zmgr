#!/usr/bin/bash
set -ex

ZONE=$1
ADDRESS="${2}/24"
NICNAME="${ZONE}0"
INTERNALSTUB="oinetint0"
GATEWAY="10.1.0.1"

if ! dladm show-vnic $NICNAME > /dev/null; then 
	dladm create-vnic -l $INTERNALSTUB $NICNAME
fi

cat <<EOF | zonecfg -z $ZONE
create -b
set zonepath=/zones/$ZONE
set brand=ipkg
set autoboot=false
set ip-type=exclusive
add net
set physical=$NICNAME
set allowed-address=$ADDRESS
set defrouter=$GATEWAY
end
verify
commit
EOF

zoneadm -z $ZONE install
