import { serializable } from '../clone'
import { DOMException } from '../exception'
import { tag } from '../host'

export class ImageData {
  readonly width: number
  readonly height: number
  readonly data: Uint8ClampedArray
  readonly colorSpace = 'srgb'

  constructor(a: number | Uint8ClampedArray, b: number, c?: number) {
    if (typeof a === 'number') {
      if (!(a > 0) || !(b > 0)) throw new DOMException('The source width or height is 0.', 'IndexSizeError')
      this.width = a
      this.height = b
      this.data = new Uint8ClampedArray(a * b * 4)
    } else {
      const height = c ?? a.length / 4 / b
      if (a.length !== b * height * 4) throw new DOMException('The input data length is not equal to (4 * width * height).', 'IndexSizeError')
      this.data = a
      this.width = b
      this.height = height
    }
  }
}
tag(ImageData)

serializable(
  ImageData,
  'ImageData',
  (image) => [image.data.slice(), image.width, image.height],
  ([data, width, height]) => new ImageData(data as Uint8ClampedArray, width as number, height as number),
)
