;; Map two legacy event prefixes to release entries.
(module
  (memory (export "memory") 17)
  (func (export "alloc") (param i32) (result i32) (i32.const 4096))

  (data (i32.const 0)   "\"message\":\"")
  (data (i32.const 16)  "SEARCH+")
  (data (i32.const 24)  "SYNC")
  (data (i32.const 64)  "{\"protocol\":1,\"output\":{\"action\":\"pass\"}}")
  (data (i32.const 128) "{\"protocol\":1,\"output\":{\"action\":\"ignore\"}}")
  (data (i32.const 192) "{\"protocol\":1,\"output\":{\"action\":\"classify\",\"type\":\"feat\",\"scope\":\"search\",\"breaking\":false,\"text\":\"Add search\"}}")

  (func $matches (param $ptr i32) (param $pattern i32) (param $len i32) (result i32)
    (loop $compare
      (if (i32.ne (i32.load8_u (local.get $ptr)) (i32.load8_u (local.get $pattern)))
        (then (return (i32.const 0))))
      (local.set $ptr (i32.add (local.get $ptr) (i32.const 1)))
      (local.set $pattern (i32.add (local.get $pattern) (i32.const 1)))
      (br_if $compare (local.tee $len (i32.sub (local.get $len) (i32.const 1)))))
    (i32.const 1))

  (func $answer (param $ptr i64) (param $len i64) (result i64)
    (i64.or (i64.shl (local.get $ptr) (i64.const 32)) (local.get $len)))

  (func (export "run") (param $ptr i32) (param $len i32) (result i64)
    ;; Locate the message member in the host's compact JSON envelope.
    (block $done (loop $scan
      (br_if $done (i32.lt_u (local.get $len) (i32.const 11)))
      (if (call $matches (local.get $ptr) (i32.const 0) (i32.const 11))
        (then
          (local.set $ptr (i32.add (local.get $ptr) (i32.const 11)))
          (if (call $matches (local.get $ptr) (i32.const 16) (i32.const 7))
            (then (return (call $answer (i64.const 192) (i64.const 113)))))
          (if (call $matches (local.get $ptr) (i32.const 24) (i32.const 4))
            (then (return (call $answer (i64.const 128) (i64.const 43)))))
          (br $done)))
      (local.set $ptr (i32.add (local.get $ptr) (i32.const 1)))
      (local.set $len (i32.sub (local.get $len) (i32.const 1)))
      (br $scan)))
    (call $answer (i64.const 64) (i64.const 41))))
