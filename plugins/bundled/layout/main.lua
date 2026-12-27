local input = ...
local selected, ids = {}, {}
for _, id in ipairs(input.selected_clips) do selected[id] = true end
for _, track in ipairs(input.timeline.tracks) do
    for _, clip in ipairs(track.clips) do
        if selected[clip.id] and clip.kind == 'text' and not clip.timer and not clip.preview_locked
            and (not clip.position_y_keyframes or #clip.position_y_keyframes == 0)
            and (clip.position_y or 0) ~= input.parameters.y then
            ids[#ids + 1] = clip.id
        end
    end
end
if #ids == 0 then return {message = '変更対象がありません。整列する字幕を選択してください。'} end
return {steps = {{name = 'svvm_align_captions', arguments = {ids = ids, y = input.parameters.y}}},
    message = #ids .. ' 件の字幕を整列しました。'}
