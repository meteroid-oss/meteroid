export const formatRate = (value?: number) => {
  return value !== undefined ? `${value.toFixed(1)}%` : 'No data'
}
