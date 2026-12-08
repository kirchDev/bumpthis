(module
  (memory (export "memory") 17)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  ;; Return a fixed JSON answer above the input buffer.
  (data (i32.const 1048576) "{\22protocol\22:1,\22output\22:42}")
  (func (export "run") (param i32 i32) (result i64)
    i64.const 4503599627370522))
