// Adaptador: el núcleo Snes_Spc de libgme con el SPC_DSP preciso de snes_spc 0.9.0 (copia de bsnes).
#ifndef SPC_DSP_ADAPTER_H
#define SPC_DSP_ADAPTER_H
#include "blargg_common.h"
#include <stdint.h>
#include "../acc/SPC_DSP.h"
class Spc_Dsp : public SPC_DSP {
public:
	void init( void* ram_64k ) { SPC_DSP::init( ram_64k, ram_64k ); }
	void disable_echo( int ) { }
};
#endif
