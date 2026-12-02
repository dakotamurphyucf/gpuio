open Core
open Multi_file_editor_support
module App = Gpuio_eio.App
module Scope = Gpuio_eio.Scope

let window app ~focus workspace =
  let window =
    App.open_window
      app
      ~focus
      ~width:780.
      ~height:500.
      ~title:"Multi-file source editor"
      (Workspace.component workspace)
    |> Or_error.ok_exn
  in
  App.Window.set_close_handler window (fun _ -> Workspace.request_window_close workspace);
  window
;;

let workspace env app directory names =
  let files = Files.create directory names |> Or_error.ok_exn in
  Workspace.create app (Eio.Stdenv.mono_clock env) files
;;

let interactive directory files =
  App.run ~max_tasks:8 (fun env app ->
    let directory = Eio.Path.(Eio.Stdenv.fs env / directory) in
    let workspace = workspace env app directory files in
    ignore (window app ~focus:true workspace : App.Window.t))
;;

let self_test directory ~measure_residency =
  let completed = ref false in
  App.run ~max_tasks:8 (fun env app ->
    let directory = Eio.Path.(Eio.Stdenv.fs env / directory) in
    let workspace = workspace env app directory Smoke_test.filenames in
    let clock = Eio.Stdenv.mono_clock env in
    let report line = Eio.Flow.copy_string (line ^ "\n") (Eio.Stdenv.stdout env) in
    let input = Eio.Buf_read.of_flow ~max_size:32 (Eio.Stdenv.stdin env) in
    let closed_checkpoint _ =
      if measure_residency && not (String.equal (Eio.Buf_read.line input) "continue")
      then failwith "Expected a closed checkpoint acknowledgement"
    in
    let window = window app ~focus:false workspace in
    Scope.start
      (App.scope app)
      ~f:(fun () ->
        Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) (fun () ->
          while not (App.Window.is_open window) do
            Eio.Time.Mono.sleep clock 0.025
          done);
        Smoke_test.run directory ~clock ~report ~closed_checkpoint app workspace)
      ~on_result:(fun result ->
        Bonsai.Effect.of_thunk (fun () ->
          Or_error.ok_exn result;
          completed := true;
          App.shutdown app))
    |> Or_error.ok_exn
    |> ignore);
  if not !completed then failwith "Sample closed before smoke checks finished"
;;

let () =
  match Array.to_list (Sys.get_argv ()) with
  | [ _; "--self-test"; directory ] -> self_test directory ~measure_residency:false
  | [ _; "--measure-residency"; directory ] -> self_test directory ~measure_residency:true
  | _ :: directory :: (_ :: _ as files) -> interactive directory files
  | _ -> failwith "Usage: multi-file editor DIRECTORY FILE [FILE [FILE]]"
;;
