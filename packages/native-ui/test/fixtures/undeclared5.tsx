/** Declares catalogue 4 and uses what catalogue 5 added. */
import { Chart, Column, Countdown, Divider, defineApp, ListRow, Meter, Stat, Text } from '../../src/index'

defineApp({
  catalog: 4,
  pages: {
    root: () => (
      <Column>
        <Countdown until={1000} />
        <ListRow title="a" time={0} />
        <Divider now />
        <Stat label="x" value="1" control={<Text>on</Text>} />
        <Chart kind="bar" series={[1]} live={{ at: 1, every: 1 }} />
        <Meter values={[1]} onSelect={() => {}} />
      </Column>
    ),
  },
})
