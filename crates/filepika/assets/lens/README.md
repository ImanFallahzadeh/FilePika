# Embedded vision models

Both ONNX files are unmodified weights from [OpenCV Zoo at 48b10fa](https://github.com/opencv/opencv_zoo/tree/48b10fa505aeb51fbd127fc60a5c660040e823b7/models). FilePika verifies the upstream Git LFS SHA-256 digests in `build.rs` and embeds the files and license texts at compile time.

| File | Original | Purpose | License |
| --- | --- | --- | --- |
| nanodet.onnx | [object_detection_nanodet_2022nov.onnx](https://github.com/opencv/opencv_zoo/blob/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/object_detection_nanodet/object_detection_nanodet_2022nov.onnx) | 80 COCO object categories | [Apache 2.0](nanodet-LICENSE.txt) |
| yunet.onnx | [face_detection_yunet_2023mar.onnx](https://github.com/opencv/opencv_zoo/blob/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_detection_yunet/face_detection_yunet_2023mar.onnx) | Face location | [MIT](yunet-LICENSE.txt) |

The test-only [astronaut photograph](https://github.com/scikit-image/scikit-image/blob/v0.25.2/skimage/data/astronaut.png) is the [public domain NASA example from scikit-image](https://scikit-image.org/docs/stable/api/skimage.data.html#skimage.data.astronaut). It is excluded from application builds.
