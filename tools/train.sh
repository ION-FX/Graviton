# tools/train.sh, for tools/release.sh and tools/build-windows.sh: lets a Graviton that counts what runs work through the
# site in tests/train. `tape` puts that site into $OUT/tape, `train PROGRAM` visits it. The counts are made anew every time,
# so they always belong to the source as it is.

# The training site as a tape, see src/net/tape.rs: a line with the request, status, headers, an empty line, the body.
put() { # FILE ADDRESS TYPE [ENCODING]
  { printf 'GET %s 0\n200 OK\ncontent-type: %s\ncache-control: max-age=3600\n%s\n' "$2" "$3" "${4:+content-encoding: $4$'\n'}"
    if [ "${4:-}" = gzip ]; then gzip -c "$1"; else cat "$1"; fi; } > "$OUT/tape/${1##*/}"
}
tape() {
  local D=tests/train S=https://train.test f
  put $D/index.html $S/ text/html gzip; put $D/frame.html https://frame.test/frame.html text/html
  for f in $D/*.js; do put "$f" "$S/${f##*/}" text/javascript gzip; done
  for f in $D/*.css; do put "$f" "$S/${f##*/}" text/css gzip; done
  for f in $D/*.{jpg,webp,png}; do put "$f" "$S/${f##*/}" "image/${f##*.}"; done
  put $D/data.json.br $S/data.json application/json br
}

# Not locked in, or it could not write the counts. Twice, as the second visit finds files and compiled scripts in the cache.
train() { # PROGRAM
  local scroll=() i visit
  for i in {1..40}; do scroll+=(--do "scroll:700,500,$((i % 9 ? 500 : -3000))" --do wait:250); done
  for visit in 1 2; do
    GRAVITON_TAPE="play:$OUT/tape" "$1" --ui --unlocked --size 1400x880 \
      --profile "$OUT/home" --open https://train.test/ "${scroll[@]}" --do move:600,300 --do wait:${TRAIN_MS:-8000} --do state: > "$OUT/train.log" 2>&1
    grep -q '"Trained"' "$OUT/train.log" || { echo "The training site did not get to its end, see $OUT/train.log" >&2; exit 1; }
  done
}
