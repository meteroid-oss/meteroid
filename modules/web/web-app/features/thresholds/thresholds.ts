import { z } from 'zod'

export const MAX_THRESHOLDS = 10

export const parseThresholds = (text: string, maxPercent = 100): number[] => {
  if (!text.trim()) return []
  const values = text.split(',').map(part => part.trim())
  const numbers = values.map(value => (/^\d+$/.test(value) ? Number(value) : NaN))
  const valid =
    numbers.length <= MAX_THRESHOLDS &&
    numbers.every(
      (value, index) =>
        value >= 1 && value <= maxPercent && (index === 0 || value > numbers[index - 1])
    )
  if (!valid)
    throw new Error(
      `Enter up to ${MAX_THRESHOLDS} increasing whole percentages between 1 and ${maxPercent}, e.g. 50, 80, 95`
    )
  return numbers
}

export const thresholdsSchemaUpTo = (maxPercent: number) =>
  z.string().superRefine((text, ctx) => {
    try {
      parseThresholds(text, maxPercent)
    } catch (error) {
      ctx.addIssue({ code: 'custom', message: (error as Error).message })
    }
  })

export const thresholdsSchema = thresholdsSchemaUpTo(100)

export const formatThresholds = (thresholds: readonly number[]): string => thresholds.join(', ')
