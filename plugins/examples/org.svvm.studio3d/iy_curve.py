def _iy_cubic(a,b,c,d,t):
    u = 1-t
    return u**3*a + 3*u*u*t*b + 3*u*t*t*c + t**3*d


def _iy_bezier(curve, t):
    points = (curve or {}).get('Points', [])
    if len(points) < 2 or t <= 0 or t >= 1:
        return t
    if curve.get('IsQuadratic'):
        if len(points) == 2:
            return t
        knots = [p['Point'] for p in points]
        def midpoint(a,b):
            return {k:(a[k]+b[k])/2 for k in 'XY'}
        anchors = [knots[0], *(midpoint(a,b) for a,b in zip(knots[1:-2],knots[2:-1])), knots[-1]]
        i = next(i for i,p in enumerate(anchors[1:]) if p['X'] >= t)
        def evaluate(axis, x):
            return (1-x)**2*anchors[i][axis] + 2*x*(1-x)*knots[i+1][axis] + x*x*anchors[i+1][axis]
    else:
        i = next(i for i,p in enumerate(points[1:]) if p['Point']['X'] >= t)
        a,b = points[i:i+2]
        def evaluate(axis, x):
            start,end = a['Point'][axis],b['Point'][axis]
            return _iy_cubic(start,start+a['ControlPoint2'][axis],end+b['ControlPoint1'][axis],end,x)
    lo, hi = 0., 1.
    for _ in range(22):
        x = (lo+hi)/2
        if evaluate('X', x) < t:
            lo = x
        else:
            hi = x
    return evaluate('Y', (lo+hi)/2)


def _iy_ease(t, kind, direction):
    def ease(x):
        if kind in (1,'Linear'):
            return x
        if kind in (2,'Sine'):
            return 1-math.cos(math.pi*x/2)
        for power,name in enumerate(('Quad','Cubic','Quart','Quint'),2):
            if kind in (power+1,name):
                return x**power
        if kind in (7,'Expo'):
            return 0 if x == 0 else 2**(10*x-10)
        if kind in (8,'Circ'):
            return 1-math.sqrt(1-x*x)
        if kind in (9,'Back'):
            return 2.70158*x**3-1.70158*x*x
        if kind in (10,'Elastic'):
            return x if x in (0,1) else -2**(10*x-10)*math.sin((10*x-10.75)*2*math.pi/3)
        if kind in (11,'Bounce'):
            y = 1-x
            for end,offset,base in [(1,0,0),(2,1.5,.75),(2.5,2.25,.9375),(3,2.625,.984375)]:
                if y*2.75 < end:
                    return 1-(y*2.75-offset)**2-base
        raise ValueError(f'未対応のイージングです: {kind}')
    if direction in (1,'In'):
        return ease(t)
    if direction in (2,'Out'):
        return 1-ease(1-t)
    if direction in (3,'InOut'):
        return ease(2*t)/2 if t<.5 else 1-ease(2-2*t)/2
    return (1-ease(1-2*t))/2 if t<.5 else (1+ease(2*t-1))/2


def _iy_path(effect, frame, offset, count):
    # Bake only the requested range. Blender's automatic handles differ from YMM's.
    keys = effect.get('Keyframes') or effect.get('KeyFrames') or []
    if len(keys)<2:
        return effect
    mode = effect.get('TimeControl',1)
    curve = effect.get('CurveType',1)
    timed = mode in (1,8,'KeyframeTime','SegmentBezier')
    def val(k,name,default=0):
        return iy_value(k,name,default,frame)
    if timed:
        keys = sorted(keys,key=lambda k:val(k,'Frame'))
    times = [val(k,'Frame') for k in keys]
    smooth = val(effect,'TimeSmoothness',5)/10
    roundness = val(effect,'CurveRoundness',5)/5
    def tangent(k,axis):
        h,v = (math.radians(val(k,'TangentAngle'+angle)) for angle in 'HV')
        return (math.cos(v)*math.cos(h),-math.sin(v),math.cos(v)*math.sin(h))['XYZ'.index(axis)]
    samples = []
    for tick in range(count):
        local = max(0,tick+offset)
        if timed:
            i = max(0,min(len(keys)-2,bisect_right(times,local)-1))
            span = times[i+1]-times[i]
            t = min(1,max(0,(local-times[i])/span)) if span else float(local>=times[i])
            if mode in (8,'SegmentBezier'):
                t = _iy_bezier(keys[i].get('SegmentTimeBezier'),t)
            else:
                t += (t*t*(3-2*t)-t)*smooth
        else:
            t = min(1,local/max(1,frame.length-1))
            if effect.get('Reverse'):
                t = 1-t
            if mode in (2,'Easing'):
                t = _iy_ease(t,effect.get('EasingType',4),effect.get('EasingMode',3))
            else:
                t = _iy_bezier(effect.get('TimeBezier'),t)
            pos = min(1,max(0,t))*(len(keys)-1)
            i = min(len(keys)-2,int(pos))
            t = pos-i
        left,right = keys[i:i+2]
        def channel(name,default=0):
            a,b = val(left,name,default),val(right,name,default)
            if curve in (1,'Straight'):
                return a+(b-a)*t
            if name in ('X','Y','Z') and curve in (3,4,'QuadraticBezier','CubicBezier'):
                h1 = a+tangent(left,name)*val(left,'TangentLengthOut',100)
                h2 = b-tangent(right,name)*val(right,'TangentLengthIn',100)
                if curve in (3,'QuadraticBezier'):
                    return (1-t)**2*a + t*(1-t)*(h1+h2) + t*t*b
                return _iy_cubic(a,h1,h2,b,t)
            prev = val(keys[i-1],name,default) if i else 2*a-b
            after = val(keys[i+2],name,default) if i+2<len(keys) else 2*b-a
            r = roundness if curve in (2,'Bezier') else 1
            return _iy_cubic(a,a+r*(b-prev)/6,b-r*(after-a)/6,b,t)
        sample = dict(Frame=tick,Fov=channel('Fov',56.7380926))
        for axis in 'XYZ':
            sample[axis] = channel(axis)
            sample['Rotation'+axis] = channel('Rotation'+axis)
            if effect.get('LookAt'):
                sample['Target'+axis] = channel('Target'+axis,1000 if axis=='Z' else 0)
        samples.append(sample)
    return dict(effect,Keyframes=samples)
