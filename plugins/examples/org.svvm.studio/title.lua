local input = ...
for _, track in ipairs(input.timeline.tracks) do
    local free = true
    for _, clip in ipairs(track.clips) do
        if clip.start_frame < input.frame + input.parameters.duration and clip.start_frame + clip.duration_frames > input.frame then
            free = false
            break
        end
    end
    if free and track.visible then
        return {steps = {{name = "svvm_add_text", arguments = {
            track_id = track.id, frame = input.frame,
            duration = input.parameters.duration, text = input.parameters.title
        }}}}
    end
end
return {message = "タイトルを置ける空きレイヤーがありません。"}
