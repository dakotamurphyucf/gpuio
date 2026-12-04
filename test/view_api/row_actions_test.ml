open Core
open Gpuio
module W = Gpuio_protocol.Wire
module Role = Gpuio_protocol.Row_actions_wire

let ok = Or_error.ok_exn
let window = Gpuio_protocol.Window_id.create ~slot:0L ~generation:1L |> ok

let%expect_test "row action policy updates stable buttons and strips" =
  let reconciler = Reconciler.create window in
  let action = View.button ~on_click:(fun () -> ()) "Copy to draft" in
  let strip = View.row_action_strip ~key:(Key.of_string_exn "actions") [ action ] |> ok in
  let row = View.column [ View.text "Saved turn"; View.row [ strip ] ] in
  assert (Result.is_error (View.row_action_strip []));
  assert (Result.is_error (View.row_action_strip [ View.text "No action" ]));
  assert (Result.is_error (View.with_row_actions (View.row []) ~reveal:Always));
  assert (
    Result.is_error (View.with_row_actions (View.row [ strip; strip ]) ~reveal:Always));
  let commit reveal =
    let row = View.with_row_actions row ~reveal |> ok in
    let update = Reconciler.prepare reconciler ~theme:Theme.default (Some row) |> ok in
    Reconciler.accept reconciler update |> ok;
    match Reconciler.message update with
    | Some (W.Message.Apply tx) -> tx.operations
    | None -> []
    | Some _ -> assert false
  in
  let added = commit Hover_or_focus in
  let owner =
    List.find_map_exn added ~f:(function
      | W.Op.Set_row_actions (owner, Some (Row Hover_or_focus)) -> Some owner
      | _ -> None)
  in
  assert (
    List.exists added ~f:(function
      | W.Op.Set_row_actions (_, Some Strip) -> true
      | _ -> false));
  assert (List.is_empty (commit Hover_or_focus));
  (match commit Always with
   | [ W.Op.Set_row_actions (actual, Some (Row Always)) ] ->
     assert (Gpuio_protocol.Node_id.equal actual owner)
   | _ -> assert false);
  print_endline "visibility updates the original row without replacing its descendants";
  [%expect {| visibility updates the original row without replacing its descendants |}]
;;

let%expect_test "paired row action operation layout" =
  let node = Gpuio_protocol.Node_id.create ~slot:1L ~generation:2L |> ok in
  List.iter
    [ Some (Role.Row Always); Some (Row Hover_or_focus); Some Strip; None ]
    ~f:(fun role ->
      let bytes =
        W.Message.encode
          (Apply
             { window
             ; base = 0L
             ; revision = 1L
             ; operations = [ Set_row_actions (node, role) ]
             })
        |> ok
      in
      print_endline
        (String.to_list bytes
         |> List.map ~f:(fun c -> sprintf "%02x" (Char.to_int c))
         |> String.concat));
  [%expect
    {|
    030001000101820102010000
    030001000101820102010001
    0300010001018201020101
    03000100010182010200
    |}]
;;
