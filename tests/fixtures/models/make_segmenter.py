"""Builds `cloud-segmenter.onnx`, a model that "segments" clouds, for tests.

    uv run --with onnx python tests/fixtures/models/make_segmenter.py

Input `image` is `[1, 2, H, W]` (blue, nir). Output `scores` is `[1, 2, H, W]`: the score of
class 0 (clear) is nir and that of class 1 (cloud) is blue, so a pixel brighter in blue than in
the near infrared is a cloud.
"""

from pathlib import Path

import onnx
from onnx import TensorProto, helper

nodes = [
    helper.make_node("Split", ["image"], ["blue", "nir"], axis=1, num_outputs=2),
    helper.make_node("Concat", ["nir", "blue"], ["scores"], axis=1),
]
graph = helper.make_graph(
    nodes,
    "clouds",
    [helper.make_tensor_value_info("image", TensorProto.FLOAT, [1, 2, None, None])],
    [helper.make_tensor_value_info("scores", TensorProto.FLOAT, [1, 2, None, None])],
)
model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 18)])
model.ir_version = 8
onnx.checker.check_model(model)
onnx.save(model, Path(__file__).with_name("cloud-segmenter.onnx"))
