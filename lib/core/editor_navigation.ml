open Core
module Source_id = Editor_document.Id

module Location = struct
  type t =
    { source : Source_id.t
    ; range : Editor_assistance.Range.t
    }

  let create ~source ~range = { source; range }
  let source t = t.source
  let range t = t.range
end

module Kind = struct
  type t =
    | Definition
    | Reference
  [@@deriving equal, sexp_of]
end

module Choice = struct
  type t =
    { kind : Kind.t
    ; location : Location.t
    }

  let kind t = t.kind
  let location t = t.location
end

module Choices = struct
  type t = Choice.t list

  let max_locations = 32

  let create ~kind locations =
    if List.length locations > max_locations
    then Or_error.errorf "at most %d source locations" max_locations
    else Ok (List.map locations ~f:(fun location -> { Choice.kind; location }))
  ;;

  let items t = t
end
