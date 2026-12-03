open Core
open Multi_file_editor_support

let report text ~page =
  let coverage, _ = Source.highlights text ~page in
  print_s ([%sexp_of: Source.Coverage.t] coverage)
;;

let%expect_test "ordinary UTF-8, CRLF, and terminal logical lines" =
  report "let café = \"á界\" 42\r\n" ~page:0;
  let text = String.concat (List.init 40 ~f:(fun _ -> "界\r\n")) in
  print_s
    ([%sexp_of: int option list]
       (List.map [ -1; 0; 1; 2 ] ~f:(fun page -> Source.page_start text ~page)));
  [%expect
    {|
    (Whole 4)
    (() (0) (200) ())
    |}]
;;

let%expect_test "exact capacity, distant page, and dense fallback" =
  let max_spans = Gpuio.Editor_document.Limits.max_highlight_spans_per_layer in
  let tokens n = String.concat (List.init n ~f:(fun _ -> "x ")) in
  report (tokens max_spans) ~page:0;
  report (tokens (max_spans + 1)) ~page:0;
  let multi = String.concat (List.init (max_spans + 1) ~f:(fun _ -> "x y\r\n")) in
  report multi ~page:0;
  report multi ~page:100;
  report multi ~page:1000;
  [%expect
    {|
    (Whole 4096)
    Plain
    (Page 80)
    (Page 80)
    Plain
    |}]
;;
