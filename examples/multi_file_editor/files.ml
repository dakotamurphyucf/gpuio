open Core
module Document = Gpuio.Editor_document
module Path = Eio.Path

type 'a t =
  { directory : 'a Path.t
  ; names : string list
  }

let names t = t.names

let create directory names =
  let valid name =
    let suffix = ".gpuio.tmp" in
    String.length name <= 100
    && (not (List.mem [ ""; "."; ".." ] name ~equal:String.equal))
    && (not (String.is_suffix name ~suffix))
    && String.for_all name ~f:(fun c ->
      Char.is_alphanum c || Char.equal c '.' || Char.equal c '-' || Char.equal c '_')
  in
  if
    List.length names < 1
    || List.length names > 3
    || List.contains_dup names ~compare:String.compare
    || not (List.for_all names ~f:valid)
  then Or_error.error_string "Use one to three distinct simple filenames"
  else Ok { directory; names }
;;

let file t name =
  if List.mem t.names name ~equal:String.equal
  then Path.(t.directory / name)
  else invalid_arg "file is outside the demo file list"
;;

let version contents =
  let digest = Document.Contents.text contents |> Md5.digest_string |> Md5.to_hex in
  Document.Backing.Version.of_string digest |> Or_error.ok_exn
;;

let metadata file =
  let stat = Path.stat ~follow:false file in
  match stat.kind with
  | `Regular_file when Int64.equal stat.nlink 1L -> Ok stat
  | _ -> Or_error.error_string "Expected a regular source file with one link"
;;

let read_file file =
  let%bind.Or_error stat = metadata file in
  Path.with_open_in file (fun input ->
    match
      Eio.Buf_read.parse
        ~max_size:(Document.Limits.max_source_bytes + 1)
        Eio.Buf_read.take_all
        input
    with
    | Ok text ->
      let%map.Or_error contents = Document.Contents.of_string text in
      contents, stat
    | Error (`Msg message) -> Or_error.error_string message)
;;

let read t name =
  try read_file (file t name) with
  | Eio.Io _ as error -> Or_error.of_exn error
;;

let load t name =
  read t name |> Result.map ~f:(fun (contents, _) -> contents, version contents)
;;

let save t name ~expected contents =
  match read t name with
  | Error _ -> Document.Save.Outcome.Failed
  | Ok (current, _) when not (Document.Backing.equal expected (Version (version current)))
    -> Conflict
  | Ok (_, stat) ->
    let target = file t name in
    let temporary = Path.(t.directory / (name ^ ".gpuio.tmp")) in
    let created = ref false in
    let remove_temporary () =
      if !created then Eio.Cancel.protect (fun () -> Path.unlink temporary)
    in
    (try
       Exn.protect
         ~f:(fun () ->
           Path.with_open_out ~create:(`Exclusive stat.perm) temporary (fun output ->
             created := true;
             Eio.Flow.copy_string (Document.Contents.text contents) output);
           let written = Path.stat ~follow:false temporary in
           if not (Int.equal written.perm stat.perm)
           then Document.Save.Outcome.Failed
           else (
             Path.rename temporary target;
             created := false;
             Document.Save.Outcome.Persisted (version contents)))
         ~finally:remove_temporary
     with
     | Eio.Io _ -> Failed)
;;
