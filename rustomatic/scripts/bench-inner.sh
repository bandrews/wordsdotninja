#!/bin/bash
# Runs inside the container (see bench.sh), or natively:
#   CPP=/path/to/find-expr RS=/path/to/rustomatic DATA=../data bash bench-inner.sh
# Prints one row per query with the best wall / user CPU seconds of RUNS
# runs for each implementation. Requires bash and GNU-ish coreutils
# (`timeout`; on macOS install coreutils or set TIMEOUT_CMD="").
CPP=${CPP:-/nbin/find-expr}
RS=${RS:-/rbin/rustomatic}
DATA=${DATA:-/data}
RUNS=${RUNS:-3}
TMO=${TMO:-300}
TIMEOUT_CMD=${TIMEOUT_CMD-timeout $TMO}
export TIMEFORMAT='%R %U'

echo "warming page cache..." >&2
cat "$DATA/wikipedia.index" "$DATA/12dicts.index" > /dev/null

# Consumer pipelines. Both implementations print '# N' every 100000 steps,
# so a step budget can be applied identically from the outside.
consume() {   # $1 = mode, $2 = arg
  case "$1" in
    full)  awk '!/^#/{n++} END{print n+0}' ;;
    head)  awk -v m="$2" '!/^#/{n++; if(n>=m) exit} END{print n+0}' ;;
    steps) awk -v m="$2" '/^#/{ if ($2+0 >= m) exit; next } {n++} END{print n+0}' ;;
  esac
}

# run BIN INDEX EXPR MODE ARG -> "wall user lines"
run() {
  local bin="$1" idx="$2" expr="$3" mode="$4" arg="$5" best=""
  local i wall user lines
  for i in $(seq 1 $RUNS); do
    { t=$( { time $TIMEOUT_CMD "$bin" "$idx" "$expr" 2>/dev/null | consume "$mode" "$arg" > /tmp/lines; } 2>&1 ); } 2>/dev/null
    lines=$(cat /tmp/lines)
    wall=${t% *}; user=${t#* }
    if [ -z "$best" ] || awk -v a="$wall" -v b="${best%% *}" 'BEGIN{exit !(a<b)}'; then best="$wall $user $lines"; fi
    # a timed-out run will not get faster; do not repeat it
    awk -v w="$wall" -v m="$TMO" 'BEGIN{exit !(w>=m)}' && break
  done
  echo "$best"
}

printf '%-9s %-46s %-12s | %9s %9s %7s | %9s %9s %7s | %6s\n' dict query mode "c++ wall" "c++ user" lines "rust wall" "rust user" lines speedup
printf '%s\n' "-------------------------------------------------------------------------------------------------------------------------------"

bench() {  # dict expr mode arg
  local idx="$DATA/$1.index"
  local c r
  c=$(run $CPP "$idx" "$2" "$3" "$4")
  r=$(run $RS  "$idx" "$2" "$3" "$4")
  set -- "$1" "$2" "$3" "$4" $c $r
  local cw=$5 cu=$6 cl=$7 rw=$8 ru=$9 rl=${10}
  local sp=$(awk -v a="$cw" -v b="$rw" 'BEGIN{ if (b>0) printf "%.1fx", a/b; else print "-" }')
  local modestr="$3"; [ -n "$4" ] && modestr="$3 $4"
  printf '%-9s %-46s %-12s | %9s %9s %7s | %9s %9s %7s | %6s\n' "$1" "$2" "$modestr" "$cw" "$cu" "$cl" "$rw" "$ru" "$rl" "$sp"
}

echo "# Search throughput (full result sets or first N lines)" >&2
bench wikipedia '<listen>'                 full
bench wikipedia 'c_t'                      full
bench wikipedia '(cat|dog)s?'              full
bench wikipedia '<tacos>&_*a'              full
bench wikipedia '_a_e_'                    head 100000
bench wikipedia '"the ___ of the ____"'    head 20000
bench wikipedia 'A{9}'                     head 20000
bench wikipedia '<eelqsuuu>'               head 5000
bench wikipedia 'q[^u]*'                   head 5000
bench wikipedia '"VCVCVCV"'                head 5000
bench 12dicts   '<listen>'                 full
bench 12dicts   '<apple>'                  full
bench 12dicts   '_a_e_'                    full
bench 12dicts   'C*V'                      head 2000
bench 12dicts   'a_*&_*z'                  head 300

echo "# Step-budgeted searches (1M steps, as the API applies)" >&2
bench wikipedia '<thequickbrown>'          steps 1000000
bench wikipedia '<abcdefghijkl>'           steps 1000000
bench wikipedia '<abcdefghijklmnop>'       steps 1000000
bench wikipedia '([aehimnprsw]*&_*a_*&_*e_*&_*h_*&_*i_*&_*m_*&_*n_*&_*p_*&_*r_*&_*s_*&_*w_*)' steps 1000000
bench wikipedia '(<(cerb)?(ecto)?(lonm)?(ddog)?(fblo)?(iero)?(skey)?(ells)?(dwhi)?(atra)?(subj)?(odan)?(thel)?>&_{24})' steps 1000000

echo "# Expression compilation only (intersection with an impossible pattern -> empty search)" >&2
bench 12dicts   '<abcdefghij>&zzzz'        full
bench 12dicts   '<abcdefghijkl>&zzzz'      full
bench 12dicts   '<abcdefghijklmn>&zzzz'    full
bench 12dicts   '<(cs)(dy)(er)(i)(mo)(n)(th)(__?)>&zzzz' full
