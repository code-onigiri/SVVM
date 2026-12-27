local input = ...
local selected, ids = {}, {}
for _, id in ipairs(input.selected_clips) do selected[id] = true end
for _, track in ipairs(input.timeline.tracks) do
    for _, clip in ipairs(track.clips) do
        if clip.voice and not clip.preview_locked and (not next(selected) or selected[clip.id]) then
            local sound = clip.sound or {}
            if (sound.volume or 100) ~= input.parameters.volume
                and (not clip.volume_keyframes or #clip.volume_keyframes == 0)
                and (not clip.pan_keyframes or #clip.pan_keyframes == 0) then
                ids[#ids + 1] = clip.id
            end
        end
    end
end
if #ids == 0 then return {message = '音量を変更するボイスがありません。'} end
return {steps = {{name = 'svvm_set_voice_volume', arguments = {ids = ids, volume = input.parameters.volume}}},
    message = #ids .. ' 件のボイスを調整しました。'}
