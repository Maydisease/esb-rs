// Generate with tools/run_oracle.sh xxhash.
package main

import (
	"encoding/binary"
	"fmt"

	"github.com/evanw/esbuild/internal/xxhash"
)

// Keep large inputs and write schedules reproducible from just a seed.
type xorshift32 uint32

func (x *xorshift32) next() uint32 {
	*x ^= *x << 13
	*x ^= *x >> 17
	*x ^= *x << 5
	return uint32(*x)
}

func write(d *xxhash.Digest, b []byte) {
	if n, err := d.Write(b); n != len(b) || err != nil {
		panic("unexpected Write result")
	}
}

func marshal(d *xxhash.Digest) []byte {
	b, err := d.MarshalBinary()
	if err != nil {
		panic(err)
	}
	return b
}

func hash(n int, seed uint32) {
	r := xorshift32(seed)
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(r.next())
	}

	d := xxhash.New()
	write(d, b)
	single := d.Sum64()
	state := marshal(d)
	d.Reset()
	empty := d.Sum64()
	write(d, nil)
	for rest := b; len(rest) > 0; {
		size := int(r.next()%47) + 1
		if size > len(rest) {
			size = len(rest)
		}
		write(d, rest[:size])
		rest = rest[size:]
	}
	write(d, nil)
	var zero xxhash.Digest
	write(&zero, b)
	fmt.Printf("hash\t%d\t%d\t%016x\t%016x\t%016x\t%016x\t%x\t%x\t%016x\n",
		n, seed, xxhash.Sum64(b), single, empty, d.Sum64(), d.Sum([]byte{0xff, 0, 1}), state, zero.Sum64())
}

// Check both errors, and continue hashing even after a rejected state.
func restore(state []byte) {
	d := xxhash.New()
	write(d, []byte("existing digest"))
	message := ""
	if err := d.UnmarshalBinary(state); err != nil {
		message = err.Error()
	}
	fmt.Printf("restore\t%x\t%s\t%016x\t%x", state, message, d.Sum64(), marshal(d))
	write(d, []byte("a suffix long enough to cross a block boundary"))
	fmt.Printf("\t%016x\t%x\n", d.Sum64(), marshal(d))
}

func main() {
	d := xxhash.New()
	fmt.Printf("size\t%d\t%d\n", d.Size(), d.BlockSize())
	r := xorshift32(0xa0761d64)
	for n := 0; n <= 1023; n++ {
		hash(n, r.next())
	}
	for _, n := range []int{4095, 4096, 4097, 65535, 65536, 65537, 1<<20 - 1, 1 << 20, 1<<20 + 1, 4<<20 + 19} {
		hash(n, r.next())
	}
	for i := 0; i < 32; i++ {
		hash(65536+int(r.next()%262144), r.next())
	}

	state := marshal(d)
	for i := 0; i < len(state); i++ {
		restore(state[:i])
	}
	restore(append(state, 0))
	for i := 0; i < 4; i++ {
		state[i] ^= 0xff
		restore(state)
		state[i] ^= 0xff
	}

	// Go accepts arbitrary lanes, lengths and unused tail bytes. Exercise
	// each tail length, including totals that wrap during the next write.
	for _, base := range []uint64{0, 32, 1 << 63, ^uint64(31)} {
		for i := uint64(0); i < 32; i++ {
			for j := 4; j < len(state); j++ {
				state[j] = byte(r.next())
			}
			binary.LittleEndian.PutUint64(state[36:44], base+i)
			restore(state)
		}
	}
}
