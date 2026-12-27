local input = ...
local p, scene = input.parameters, input.timeline
if #input.selected_clips ~= 1 then error('字幕または図形を１つ選択してください。') end
local clip
for _, track in ipairs(scene.tracks) do
    for _, c in ipairs(track.clips) do
        if c.id == input.selected_clip then clip = c end
    end
end
if not clip or clip.preview_locked or clip.timer or clip.transition or not (clip.kind == 'text' or clip.shape) then
    error('ロックされていない通常の字幕か図形を選択してください。')
end
local span = math.min(p.frames, clip.duration_frames - 1)
if span < 1 then error('２フレーム以上のアイテムを選択してください。') end
local steps = {}
local function edit(name, args)
    args.clip_id = clip.id
    steps[#steps + 1] = {name = 'svvm_' .. name, arguments = args}
end
local function effect(data) edit('add_effect', {effect = data}) end
local function standard(name, args) effect({standard = name, parameters = args}) end
local function motion(prop, from, to, easing)
    local field = prop == 'x' and 'position_x' or prop
    local keys = clip[field .. '_keyframes']
    if keys and #keys > 0 then return end
    edit('set_keyframe', {property = prop, frame = clip.start_frame, value = from, interpolation = easing})
    edit('set_keyframe', {property = prop, frame = clip.start_frame + span, value = to, interpolation = 'linear'})
end
local function caption()
    if clip.kind ~= 'text' then error('この演出には字幕を選択してください。') end
    return clip.text_style or {}
end
local function entrance(name, args, easing)
    args.IsOutEffect = false
    args.EffectTimeSeconds = span * scene.frame_rate_den / scene.frame_rate_num
    args.EasingType = easing
    standard(name, args)
end
if p.recipe == '漫画ツッコミ' then
    local style = caption()
    if style.split_by_character then error('「文字ごとに分割」をオフにしてから適用してください。') end
    style.bold, style.fill, style.outline, style.outline_width = true, 0xffdb47, 0x241532, 4
    edit('set_text_style', {settings = style})
    standard('ComicBalloonEffect', {Padding=24, Outline=5, Lines=72, Color='#FFFAE8', Color2='#241532'})
    motion('scale', clip.scale * 0.25, clip.scale, 'elastic-out')
elseif p.recipe == '一文字ずつ弾む' then
    local style = caption()
    style.split_by_character = true
    local ms = 1000 * scene.frame_rate_den / scene.frame_rate_num
    style.display_interval_ms = math.min(ms * 2, math.max(0, (clip.duration_frames - 1) * ms / math.max(1, utf8.len(clip.name))))
    edit('set_text_style', {settings = style})
    entrance('InOutMoveEffect', {Value2=-(style.font_size or 48) * 0.8}, 'Bounce')
elseif p.recipe == '残像スライド' then
    motion('x', clip.position_x - scene.width * 0.32, clip.position_x, 'sine-out')
    standard('MotionTrailEffect', {Count=4, LagFrames=math.max(1, math.floor(span / 8)), Attenuation=32})
elseif p.recipe == 'ネオン字幕' then
    local style = caption()
    style.outline, style.outline_width = 0x27e6ff, 2
    edit('set_text_style', {settings = style})
    effect({kind='chromatic_aberration', strength=2})
    effect({kind='bloom', strength=145, threshold=18, blur=14, fixed_size=false, colorize=true, color_argb=0xff27e6ff})
    entrance('InOutGaussianBlurEffect', {Value=8}, 'Cubic')
elseif p.recipe == '縞抜き' then
    standard('StripePatternEffect', {Period=24, Width=6, Cutout=true})
    motion('scale', clip.scale * 0.6, clip.scale, 'bounce-out')
elseif p.recipe == '円周リピート' then
    standard('CircularDuplicatorEffect', {Count=6, Radius=math.min(scene.width,scene.height) / 4, IsSyncedAngle=false})
    local angle = clip.rotation or 0
    motion('rotation', angle, angle + 120, 'sine-in-out')
end
return {steps = steps}
