include Search_bar_component

module Target = struct
  type t = Search_bar_component.target

  let create ~snapshot ~command = { Search_bar_component.search = snapshot; command }
end

let create_for_target window ~target graph =
  Search_bar_component.create (App.Window.Expert.editor_command window) ~target graph
;;

let create window ~editor graph =
  let target =
    Bonsai.Cont.map editor ~f:(fun editor ->
      Target.create
        ~snapshot:(Text_input.search_snapshot editor)
        ~command:(Text_input.search_command editor))
  in
  create_for_target window ~target graph
;;
