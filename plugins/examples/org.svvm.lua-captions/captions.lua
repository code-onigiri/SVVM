local input = ...
local steps = {}
local duration = input.parameters.duration
for _, track in ipairs(input.timeline.tracks) do
    if track.kind == 'mixed' or track.kind == 'text' then
        for caption in input.parameters.text:gmatch('[^|]+') do
            if caption:find('%S') then
                table.insert(steps, {name = 'svvm_add_text', arguments = {
                    track_id = track.id, frame = input.frame + #steps * duration,
                    duration = duration, text = caption
                }})
            end
        end
        if #steps == 0 then return {message = '字幕を入力してください。'} end
        return {steps = steps}
    end
end
return {message = '字幕を配置できるレイヤーがありません。'}
