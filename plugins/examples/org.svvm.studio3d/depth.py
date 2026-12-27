def studio_depth(scene, folder):
    """Pack camera distance into two lossless bytes (1 unit = 100 SVVM px)."""
    import bpy
    layer = scene.view_layers[0]
    layer.use_pass_z = True
    tree = bpy.data.node_groups.new('SVVM depth', 'CompositorNodeTree')
    # Never run a source .blend's compositor or its File Output nodes.
    scene.compositing_node_group = tree
    scene.render.use_compositing = True
    nodes, link = tree.nodes, tree.links.new
    source = nodes.new('CompositorNodeRLayers')
    source.layer = layer.name
    tree.interface.new_socket(name='Image', in_out='OUTPUT', socket_type='NodeSocketColor')
    link(source.outputs['Image'], nodes.new('NodeGroupOutput').inputs[0])

    def op(name, value, operand=0):
        node = nodes.new('ShaderNodeMath')
        node.operation = name
        link(value, node.inputs[0])
        node.inputs[1].default_value = operand
        return node.outputs[0]

    # Integer and fractional parts of distance in quarter-units. Cap before splitting.
    z = op('MINIMUM', op('MULTIPLY', source.outputs['Depth'], 4), 255.999)
    color = nodes.new('CompositorNodeCombineColor')
    link(op('DIVIDE', op('FLOOR', z), 255), color.inputs[0])
    link(op('FRACT', z), color.inputs[1])
    color.inputs[2].default_value = 0
    color.inputs[3].default_value = 1
    output = nodes.new('CompositorNodeOutputFile')
    output.format.media_type = 'IMAGE'
    output.directory = str(folder)
    output.file_name = 'depth_######'
    output.file_output_items.clear()
    output.file_output_items.new('RGBA', 'Z')
    output.format.file_format = 'PNG'
    output.format.color_mode = 'RGB'
    output.format.color_depth = '8'
    output.format.color_management = 'OVERRIDE'
    output.format.view_settings.view_transform = 'Raw'
    output.format.view_settings.look = 'None'
    output.format.view_settings.exposure = 0
    output.format.view_settings.gamma = 1
    scene.render.dither_intensity = 0
    link(color.outputs[0], output.inputs[0])
