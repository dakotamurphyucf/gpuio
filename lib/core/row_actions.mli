module Reveal : sig
  type t = Gpuio_protocol.Row_actions_wire.Reveal.t =
    | Always
    | Hover_or_focus
    (** [Hover_or_focus] reveals on whole-row pointer hover or focus within the
      row. Until a window observes hover-capable input, or after direct touch,
      actions remain visible. [Always] keeps the same actions visible in every
      input mode. Both policies retain keyboard and accessibility access. *)
end
