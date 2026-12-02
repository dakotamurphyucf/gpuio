open Core
module App = Gpuio_eio.App
module Scope = Gpuio_eio.Scope
module Command = Gpuio.Command
module Menu = Gpuio.Menu
module View = Gpuio_bonsai.View
module E = Bonsai.Effect

let workspace app window _graph =
  let quit = Command.Id.of_string "quit" |> Or_error.ok_exn in
  let commands =
    Command.Registry.create
      [ Command.create
          ~id:quit
          ~label:"Quit GPUIO"
          ~on_invoke:(fun () -> E.of_sync_fun App.request_quit app)
          ()
        |> Or_error.ok_exn
      ]
    |> Or_error.ok_exn
  in
  let menu = Menu.create ~label:"Quit Policy" [ Command quit ] |> Or_error.ok_exn in
  Bonsai.Cont.return
    (View.command_scope
       ~commands
       [ View.menu_bar ~platform:true [ menu ] |> Or_error.ok_exn
       ; View.button
           "Close workspace"
           ~on_click:(E.of_sync_fun App.Window.request_close window)
       ])
;;

let run () =
  let attempts = ref 0
  and denied = ref 0
  and window_allows = ref 0
  and app_cancellations = ref 0
  and worker_joins = ref 0 in
  App.run ~exit_on_last_window:false (fun env app ->
    let scope = App.scope app in
    let (_ : unit -> unit) =
      Scope.on_cancel scope (fun () -> incr app_cancellations) |> Or_error.ok_exn
    in
    let ticks = ref 0 in
    Scope.start
      scope
      ~f:(fun () ->
        Exn.protect
          ~finally:(fun () -> incr worker_joins)
          ~f:(fun () ->
            while true do
              Eio.Time.sleep (Eio.Stdenv.clock env) 0.01;
              incr ticks
            done))
      ~on_result:(fun (_ : unit Or_error.t) -> E.Ignore)
    |> Or_error.ok_exn
    |> ignore;
    let (_ : App.Window.t) =
      App.open_window
        app
        ~focus:true
        ~title:"Quit policy workspace"
        ~width:440.
        ~height:240.
        (workspace app)
      |> Or_error.ok_exn
    in
    App.set_quit_handler app (fun () ->
      E.Expert.of_fun ~f:(fun ~callback ->
        assert (!app_cancellations = 0 && !worker_joins = 0);
        incr attempts;
        let attempt = !attempts in
        let windowless = (App.diagnostics app).windows = 0 in
        let settled = ref false in
        let settle ~source (decision : Gpuio.Window.Close_decision.t) =
          if not !settled
          then (
            settled := true;
            (match decision with
             | Keep_open ->
               incr denied;
               Eio.traceln
                 "QUIT_DENIED attempt=%d ticks=%d source=%s"
                 attempt
                 !ticks
                 source
             | Allow -> ());
            callback decision)
        in
        let component window _graph =
          let keep_working =
            E.of_thunk (fun () ->
              settle ~source:"button" Keep_open;
              App.Window.request_close window)
          in
          let quit = E.of_thunk (fun () -> settle ~source:"confirm" Allow) in
          Bonsai.Cont.return
            (View.column
               [ View.button "Keep working" ~on_click:keep_working
               ; View.button "Quit application" ~on_click:quit
               ])
        in
        let confirmation =
          App.open_window
            app
            ~focus:true
            ~title:"Quit policy confirmation"
            ~width:400.
            ~height:220.
            component
          |> Or_error.ok_exn
        in
        let (_ : unit -> unit) =
          Scope.on_cancel (App.Window.scope confirmation) (fun () ->
            settle ~source:"dismissal" Keep_open)
          |> Or_error.ok_exn
        in
        App.Window.set_close_handler confirmation (fun reason ->
          E.of_thunk (fun () ->
            (match reason with
             | Application_quit -> incr window_allows
             | _ -> ());
            Gpuio.Window.Close_decision.Allow));
        Eio.traceln
          "QUIT_CONFIRM attempt=%d windowless=%b ticks=%d"
          attempt
          windowless
          !ticks)));
  assert (!attempts = 3 && !denied = 2 && !window_allows = 1);
  assert (!app_cancellations = 1 && !worker_joins = 1);
  Eio.traceln
    "GPUIO_NATIVE_QUIT_OK attempts=3 denied=2 window_allows=1 app_cancellations=1 \
     worker_joins=1"
;;
