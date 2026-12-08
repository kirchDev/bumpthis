(module
  (memory (export "memory") 17)
  (func (export "alloc") (param i32) (result i32) (i32.const 4096))
  ;; The quoted JSON string includes the blank line and ends immediately after "body".
  (data (i32.const 0) "\"SEARCH+ enable\\n\\nbody\"")
  (data (i32.const 64) "{\"protocol\":1,\"output\":{\"action\":\"pass\"}}")
  (data (i32.const 128) "{\"protocol\":1,\"output\":{\"action\":\"classify\",\"type\":\"feat\",\"breaking\":false,\"text\":\"Add search\"}}")
  (func (export "run") (param $ptr i32) (param $len i32) (result i64)
    (local $i i32)
    (loop $scan
      (if (i32.lt_u (local.get $len) (i32.const 24))
        (then (return (i64.or (i64.shl (i64.const 64) (i64.const 32)) (i64.const 41)))))
      (local.set $i (i32.const 0))
      (block $different (loop $compare
        (br_if $different (i32.ne
          (i32.load8_u (i32.add (local.get $ptr) (local.get $i)))
          (i32.load8_u (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br_if $compare (i32.lt_u (local.get $i) (i32.const 24)))
        (return (i64.or (i64.shl (i64.const 128) (i64.const 32)) (i64.const 96)))))
      (local.set $ptr (i32.add (local.get $ptr) (i32.const 1)))
      (local.set $len (i32.sub (local.get $len) (i32.const 1)))
      (br $scan))
    unreachable))
